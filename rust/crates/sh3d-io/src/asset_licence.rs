use crate::archive::write_sh3d_inner;
use crate::{Sh3dError, Sh3dWriteOptions};
use serde::{Deserialize, Serialize};
use sh3d_core::Home;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, Write};
use std::path::{Component, Path};
use zip::ZipArchive;

pub const ASSET_LICENCE_MANIFEST_ENTRY: &str = "AssetLicenceManifest.json";
const ASSET_LICENCE_MANIFEST_SCHEMA_VERSION: u32 = 1;
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssetLicenceIdentity {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssetProvenance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_metadata: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence: Option<AssetLicenceIdentity>,
    #[serde(default)]
    pub ue_only: bool,
}

impl AssetProvenance {
    pub fn is_unknown(&self) -> bool {
        self.source_url.is_none()
            && self.source_metadata.is_empty()
            && self.licence.is_none()
            && !self.ue_only
    }

    /// Provenance is evidence, never a legal decision made by this application.
    pub fn claims_redistribution_permission(&self) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssetLicenceManifestEntry {
    pub asset_id: String,
    pub archive_entry: String,
    pub content_sha256: String,
    #[serde(default)]
    pub provenance: AssetProvenance,
    /// Maps a material role (for example `normal`) to another manifest asset id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub technical_texture_bindings: BTreeMap<String, String>,
}

impl AssetLicenceManifestEntry {
    pub fn for_bytes(
        asset_id: impl Into<String>,
        archive_entry: impl Into<String>,
        bytes: &[u8],
        provenance: AssetProvenance,
    ) -> Self {
        Self {
            asset_id: asset_id.into(),
            archive_entry: archive_entry.into(),
            content_sha256: sha256_hex(bytes),
            provenance,
            technical_texture_bindings: BTreeMap::new(),
        }
    }

    pub fn validate_bytes(&self, bytes: &[u8]) -> Result<(), Sh3dError> {
        let actual = sha256_hex(bytes);
        if actual == self.content_sha256 {
            Ok(())
        } else {
            Err(manifest_error(format!(
                "asset {:?} expected SHA-256 {}, found {actual}",
                self.asset_id, self.content_sha256
            )))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssetLicenceManifest {
    pub schema_version: u32,
    pub assets: Vec<AssetLicenceManifestEntry>,
}

impl AssetLicenceManifest {
    pub fn new(assets: Vec<AssetLicenceManifestEntry>) -> Self {
        Self {
            schema_version: ASSET_LICENCE_MANIFEST_SCHEMA_VERSION,
            assets,
        }
    }

    pub fn validate_structure(&self) -> Result<(), Sh3dError> {
        if self.schema_version != ASSET_LICENCE_MANIFEST_SCHEMA_VERSION {
            return Err(manifest_error(format!(
                "unsupported schema version {}",
                self.schema_version
            )));
        }
        let mut asset_ids = BTreeSet::new();
        let mut archive_entries = BTreeSet::new();
        for asset in &self.assets {
            if asset.asset_id.trim().is_empty() {
                return Err(manifest_error("asset id must not be empty"));
            }
            if !asset_ids.insert(asset.asset_id.as_str()) {
                return Err(manifest_error(format!(
                    "duplicate asset id {:?}",
                    asset.asset_id
                )));
            }
            if !is_safe_archive_entry(&asset.archive_entry) {
                return Err(manifest_error(format!(
                    "unsafe archive entry {:?}",
                    asset.archive_entry
                )));
            }
            if !archive_entries.insert(asset.archive_entry.as_str()) {
                return Err(manifest_error(format!(
                    "contradictory asset references share archive entry {:?}",
                    asset.archive_entry
                )));
            }
            if asset.content_sha256.len() != 64
                || !asset
                    .content_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            {
                return Err(manifest_error(format!(
                    "asset {:?} has an invalid SHA-256 digest",
                    asset.asset_id
                )));
            }
            if asset
                .provenance
                .licence
                .as_ref()
                .is_some_and(|licence| licence.label.trim().is_empty())
            {
                return Err(manifest_error(format!(
                    "asset {:?} has a licence without an identity or label",
                    asset.asset_id
                )));
            }
        }
        for asset in &self.assets {
            for target in asset.technical_texture_bindings.values() {
                if !asset_ids.contains(target.as_str()) {
                    return Err(manifest_error(format!(
                        "asset {:?} references unknown technical texture asset {:?}",
                        asset.asset_id, target
                    )));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn validate_entries<'a>(
        &self,
        entries: impl Fn(&str) -> Option<&'a [u8]>,
    ) -> Result<(), Sh3dError> {
        self.validate_structure()?;
        for asset in &self.assets {
            let bytes = entries(&asset.archive_entry).ok_or_else(|| {
                manifest_error(format!(
                    "asset {:?} references missing archive entry {:?}",
                    asset.asset_id, asset.archive_entry
                ))
            })?;
            asset.validate_bytes(bytes)?;
        }
        Ok(())
    }

    pub(crate) fn remap_archive_entries(
        &self,
        names: &std::collections::HashMap<String, String>,
    ) -> Self {
        let mut rebound = self.clone();
        for asset in &mut rebound.assets {
            if let Some(name) = names.get(&asset.archive_entry) {
                asset.archive_entry.clone_from(name);
            }
        }
        rebound
    }
}

pub fn write_sh3d_with_asset_licence_manifest<W: Write + Seek>(
    writer: W,
    home: &Home,
    options: &Sh3dWriteOptions,
    manifest: &AssetLicenceManifest,
) -> Result<W, Sh3dError> {
    write_sh3d_inner(writer, home, options, true, Some(manifest))
        .map_err(Sh3dError::normalize_interrupted)
}

pub fn save_sh3d_with_asset_licence_manifest(
    path: impl AsRef<Path>,
    home: &Home,
    options: &Sh3dWriteOptions,
    manifest: &AssetLicenceManifest,
) -> Result<(), Sh3dError> {
    crate::archive::save_sh3d_inner(path.as_ref(), home, options, true, Some(manifest))
        .map_err(Sh3dError::normalize_interrupted)
}

pub fn read_asset_licence_manifest<R: Read + Seek>(
    reader: R,
) -> Result<Option<AssetLicenceManifest>, Sh3dError> {
    let mut archive = ZipArchive::new(reader)?;
    let manifest_bytes = match archive.by_name(ASSET_LICENCE_MANIFEST_ENTRY) {
        Ok(mut entry) => read_bounded(&mut entry, MAX_MANIFEST_BYTES)?,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let manifest = decode_manifest(&manifest_bytes)?;
    manifest.validate_structure()?;
    for asset in &manifest.assets {
        let mut entry = archive.by_name(&asset.archive_entry).map_err(|_| {
            manifest_error(format!(
                "asset {:?} references missing archive entry {:?}",
                asset.asset_id, asset.archive_entry
            ))
        })?;
        let size = entry.size();
        if size > MAX_ASSET_BYTES {
            return Err(manifest_error(format!(
                "asset {:?} exceeds {MAX_ASSET_BYTES} byte limit",
                asset.asset_id
            )));
        }
        let bytes = read_bounded(&mut entry, size)?;
        asset.validate_bytes(&bytes)?;
    }
    Ok(Some(manifest))
}

pub(crate) fn decode_and_validate_manifest<'a>(
    bytes: &[u8],
    entries: impl Fn(&str) -> Option<&'a [u8]>,
) -> Result<AssetLicenceManifest, Sh3dError> {
    let manifest = decode_manifest(bytes)?;
    manifest.validate_entries(entries)?;
    Ok(manifest)
}

fn decode_manifest(bytes: &[u8]) -> Result<AssetLicenceManifest, Sh3dError> {
    serde_json::from_slice(bytes)
        .map_err(|error| manifest_error(format!("malformed JSON: {error}")))
}

fn read_bounded(reader: &mut impl Read, limit: u64) -> Result<Vec<u8>, Sh3dError> {
    let mut bytes = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(manifest_error(format!("entry exceeds {limit} byte limit")));
    }
    Ok(bytes)
}

fn is_safe_archive_entry(value: &str) -> bool {
    !value.is_empty()
        && !value.contains('\\')
        && Path::new(value)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn manifest_error(message: impl Into<String>) -> Sh3dError {
    Sh3dError::AssetLicenceManifest(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Sh3dContentMode, Sh3dWriteOptions, read_home};
    use sh3d_content::ContentRef;
    use sh3d_core::{ContentProperty, Home, HomePieceOfFurniture, ObjectId};
    use std::collections::BTreeMap;
    use std::io::{Cursor, Write};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    #[test]
    fn portable_home_round_trip_preserves_exact_asset_provenance_without_decisions() {
        let directory = tempfile::tempdir().unwrap();
        let asset_path = directory.path().join("chair.glb");
        let normal_path = directory.path().join("chair-normal.png");
        std::fs::write(&asset_path, b"exact imported bytes").unwrap();
        std::fs::write(&normal_path, b"exact technical texture bytes").unwrap();
        let mut chair = AssetLicenceManifestEntry::for_bytes(
            "chair",
            "asset",
            b"exact imported bytes",
            AssetProvenance {
                source_url: Some("https://www.fab.com/listings/chair".to_owned()),
                source_metadata: BTreeMap::from([("creator".to_owned(), "Artist".to_owned())]),
                licence: Some(AssetLicenceIdentity {
                    label: "CC-BY-4.0".to_owned(),
                    version: Some("4.0".to_owned()),
                    url: Some("https://creativecommons.org/licenses/by/4.0/".to_owned()),
                }),
                ue_only: false,
            },
        );
        chair
            .technical_texture_bindings
            .insert("normal".to_owned(), "chair-normal".to_owned());
        let manifest = AssetLicenceManifest::new(vec![
            chair,
            AssetLicenceManifestEntry::for_bytes(
                "chair-normal",
                "normal",
                b"exact technical texture bytes",
                AssetProvenance::default(),
            ),
        ]);
        let mut home = Home::default();
        let mut piece =
            HomePieceOfFurniture::new(ObjectId::from("chair"), "Chair", 10.0, 10.0, 10.0);
        piece.model = Some(ContentProperty("asset".to_owned()));
        piece.icon = Some(ContentProperty("normal".to_owned()));
        home.furniture.push(piece);
        let options = Sh3dWriteOptions {
            content: Sh3dContentMode::IncludeAllContent(BTreeMap::from([
                ("asset".to_owned(), ContentRef::file(&asset_path)),
                ("normal".to_owned(), ContentRef::file(&normal_path)),
            ])),
            ..Default::default()
        };

        let bytes = write_sh3d_with_asset_licence_manifest(
            Cursor::new(Vec::new()),
            &home,
            &options,
            &manifest,
        )
        .unwrap()
        .into_inner();
        let loaded = read_home(Cursor::new(bytes.clone())).unwrap();

        let mut expected_manifest = manifest.clone();
        expected_manifest.assets[0].archive_entry = "0".to_owned();
        expected_manifest.assets[1].archive_entry = "1".to_owned();

        assert_eq!(
            loaded.asset_licence_manifest.as_ref(),
            Some(&expected_manifest)
        );
        assert_eq!(loaded.home.furniture[0].model.as_ref().unwrap().0, "0");
        assert_eq!(loaded.home.furniture[0].icon.as_ref().unwrap().0, "1");
        assert_eq!(
            read_asset_licence_manifest(Cursor::new(bytes)).unwrap(),
            loaded.asset_licence_manifest
        );
        let encoded = serde_json::to_value(loaded.asset_licence_manifest.unwrap()).unwrap();
        assert!(encoded.to_string().find("decision").is_none());

        let saved_path = directory.path().join("portable.sh3d");
        save_sh3d_with_asset_licence_manifest(&saved_path, &home, &options, &manifest).unwrap();
        assert_eq!(
            read_home(std::fs::File::open(saved_path).unwrap())
                .unwrap()
                .asset_licence_manifest,
            Some(expected_manifest)
        );
    }

    #[test]
    fn missing_provenance_stays_explicitly_unknown() {
        let provenance = AssetProvenance::default();
        assert!(provenance.is_unknown());
        assert!(provenance.licence.is_none());
        assert!(!provenance.claims_redistribution_permission());
    }

    #[test]
    fn multipart_manifest_siblings_follow_archive_allocation_remapping() {
        let directory = tempfile::tempdir().unwrap();
        let bundle_path = directory.path().join("chair.zip");
        let mut bundle = ZipWriter::new(std::fs::File::create(&bundle_path).unwrap());
        bundle
            .start_file("chair.obj", SimpleFileOptions::default())
            .unwrap();
        bundle.write_all(b"chair obj").unwrap();
        bundle
            .start_file("normal.png", SimpleFileOptions::default())
            .unwrap();
        bundle.write_all(b"normal bytes").unwrap();
        bundle.finish().unwrap();
        let root_locator = format!("jar:file:{}!/chair.obj", bundle_path.display());
        let normal_locator = format!("jar:file:{}!/normal.png", bundle_path.display());
        let mut root = AssetLicenceManifestEntry::for_bytes(
            "chair",
            &root_locator,
            b"chair obj",
            AssetProvenance::default(),
        );
        root.technical_texture_bindings
            .insert("normal".to_owned(), "chair-normal".to_owned());
        let manifest = AssetLicenceManifest::new(vec![
            root,
            AssetLicenceManifestEntry::for_bytes(
                "chair-normal",
                normal_locator,
                b"normal bytes",
                AssetProvenance::default(),
            ),
        ]);
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("chair", "Chair", 1.0, 1.0, 1.0);
        piece.model = Some(ContentProperty(root_locator.clone()));
        home.furniture.push(piece);
        let options = Sh3dWriteOptions {
            content: Sh3dContentMode::IncludeAllContent(BTreeMap::from([(
                root_locator,
                ContentRef::archive_entry(&bundle_path, "chair.obj"),
            )])),
            ..Default::default()
        };

        let bytes = write_sh3d_with_asset_licence_manifest(
            Cursor::new(Vec::new()),
            &home,
            &options,
            &manifest,
        )
        .unwrap()
        .into_inner();
        let loaded = read_asset_licence_manifest(Cursor::new(bytes))
            .unwrap()
            .unwrap();

        assert_eq!(loaded.assets[0].archive_entry, "0/chair.obj");
        assert_eq!(loaded.assets[1].archive_entry, "0/normal.png");
    }

    #[test]
    fn digest_deduplicated_multipart_aliases_still_remap_manifest_siblings() {
        let directory = tempfile::tempdir().unwrap();
        let bundle_path = directory.path().join("chair.zip");
        let mut bundle = ZipWriter::new(std::fs::File::create(&bundle_path).unwrap());
        bundle
            .start_file("chair.obj", SimpleFileOptions::default())
            .unwrap();
        bundle.write_all(b"chair obj").unwrap();
        bundle
            .start_file("normal.png", SimpleFileOptions::default())
            .unwrap();
        bundle.write_all(b"normal bytes").unwrap();
        bundle.finish().unwrap();
        let first = "jar:file:first!/chair.obj".to_owned();
        let alias = "jar:file:second!/normal.png".to_owned();
        let manifest = AssetLicenceManifest::new(vec![AssetLicenceManifestEntry::for_bytes(
            "chair-normal",
            &alias,
            b"normal bytes",
            AssetProvenance::default(),
        )]);
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("chair", "Chair", 1.0, 1.0, 1.0);
        piece.model = Some(ContentProperty(first.clone()));
        piece.icon = Some(ContentProperty(alias.clone()));
        home.furniture.push(piece);
        let options = Sh3dWriteOptions {
            content: Sh3dContentMode::IncludeAllContent(BTreeMap::from([
                (first, ContentRef::archive_entry(&bundle_path, "chair.obj")),
                (alias, ContentRef::archive_entry(&bundle_path, "normal.png")),
            ])),
            ..Default::default()
        };

        let bytes = write_sh3d_with_asset_licence_manifest(
            Cursor::new(Vec::new()),
            &home,
            &options,
            &manifest,
        )
        .unwrap()
        .into_inner();
        let loaded_home = read_home(Cursor::new(bytes)).unwrap();
        let loaded = loaded_home.asset_licence_manifest.unwrap();

        assert_eq!(loaded.assets[0].archive_entry, "0/normal.png");
        assert_eq!(
            loaded_home.home.furniture[0].model.as_ref().unwrap().0,
            "0/chair.obj"
        );
        assert_eq!(
            loaded_home.home.furniture[0].icon.as_ref().unwrap().0,
            "0/normal.png"
        );
    }

    #[test]
    fn changed_content_or_invalid_archive_reference_is_rejected() {
        let entry = AssetLicenceManifestEntry::for_bytes(
            "chair",
            "0",
            b"expected",
            AssetProvenance::default(),
        );
        assert!(entry.validate_bytes(b"changed").is_err());

        let unsafe_entry = AssetLicenceManifestEntry::for_bytes(
            "chair",
            "../outside",
            b"expected",
            AssetProvenance::default(),
        );
        assert!(
            AssetLicenceManifest::new(vec![unsafe_entry])
                .validate_structure()
                .is_err()
        );
    }

    #[test]
    fn changed_licence_identity_is_not_the_same_manifest_evidence() {
        let provenance = |label: &str| AssetProvenance {
            licence: Some(AssetLicenceIdentity {
                label: label.to_owned(),
                version: None,
                url: None,
            }),
            ..Default::default()
        };
        let first = AssetLicenceManifest::new(vec![AssetLicenceManifestEntry::for_bytes(
            "chair",
            "0",
            b"same bytes",
            provenance("Licence A"),
        )]);
        let changed = AssetLicenceManifest::new(vec![AssetLicenceManifestEntry::for_bytes(
            "chair",
            "0",
            b"same bytes",
            provenance("Licence B"),
        )]);

        assert_ne!(first, changed);
    }

    #[test]
    fn missing_manifest_asset_entry_fails_before_archive_is_written() {
        let manifest = AssetLicenceManifest::new(vec![AssetLicenceManifestEntry::for_bytes(
            "chair",
            "99",
            b"missing",
            AssetProvenance::default(),
        )]);
        let error = write_sh3d_with_asset_licence_manifest(
            Cursor::new(Vec::new()),
            &Home::default(),
            &Sh3dWriteOptions::default(),
            &manifest,
        )
        .unwrap_err();

        assert!(matches!(error, Sh3dError::AssetLicenceManifest(_)));
    }
}
