//! Decision-free archive evidence coordinated with local-only licence choices.

use eframe::egui;
use serde::{Deserialize, Serialize};
use sh3d_core::{ContentProperty, Home};
use sh3d_io::{AssetLicenceManifest, AssetLicenceManifestEntry, replace_content_locator};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use tempfile::NamedTempFile;
use thiserror::Error;

use crate::dialog_theme as theme;

const LOCAL_DECISIONS_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewContext {
    SenderBeforeShare,
    RecipientFirstOpen,
    RevisitLocalDecisions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalDecision {
    Accepted,
    Declined,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum LicenceDecisionIdentity {
    Unknown,
    Identified {
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecisionKey {
    pub content_sha256: String,
    pub licence: LicenceDecisionIdentity,
}

impl DecisionKey {
    pub fn from_asset(asset: &AssetLicenceManifestEntry) -> Self {
        Self {
            content_sha256: asset.content_sha256.clone(),
            licence: asset
                .provenance
                .licence
                .as_ref()
                .map(|licence| LicenceDecisionIdentity::Identified {
                    label: licence.label.clone(),
                    version: licence.version.clone(),
                    url: licence.url.clone(),
                })
                .unwrap_or(LicenceDecisionIdentity::Unknown),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DecisionRecord {
    key: DecisionKey,
    decision: LocalDecision,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DecisionFile {
    schema_version: u32,
    decisions: Vec<DecisionRecord>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalAssetDecisions {
    decisions: BTreeMap<DecisionKey, LocalDecision>,
}

impl LocalAssetDecisions {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, DecisionStoreError> {
        let path = path.as_ref();
        if !path.exists() {
            return Ok(Self::default());
        }
        let file: DecisionFile = serde_json::from_slice(&fs::read(path)?)?;
        if file.schema_version != LOCAL_DECISIONS_SCHEMA_VERSION {
            return Err(DecisionStoreError::UnsupportedSchema(file.schema_version));
        }
        let mut decisions = BTreeMap::new();
        for record in file.decisions {
            if decisions
                .insert(record.key.clone(), record.decision)
                .is_some()
            {
                return Err(DecisionStoreError::DuplicateKey(record.key));
            }
        }
        Ok(Self { decisions })
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), DecisionStoreError> {
        let path = path.as_ref();
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let file = DecisionFile {
            schema_version: LOCAL_DECISIONS_SCHEMA_VERSION,
            decisions: self
                .decisions
                .iter()
                .map(|(key, decision)| DecisionRecord {
                    key: key.clone(),
                    decision: *decision,
                })
                .collect(),
        };
        let mut temporary = NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(temporary.as_file_mut(), &file)?;
        temporary.as_file_mut().sync_all()?;
        temporary
            .persist(path)
            .map_err(|error| DecisionStoreError::Io(error.error))?;
        Ok(())
    }

    pub fn record(&mut self, key: DecisionKey, decision: LocalDecision) {
        self.decisions.insert(key, decision);
    }

    pub fn decision_for(&self, key: &DecisionKey) -> Option<LocalDecision> {
        self.decisions.get(key).copied()
    }

    pub fn is_available(&self, asset: &AssetLicenceManifestEntry) -> bool {
        self.decision_for(&DecisionKey::from_asset(asset)) == Some(LocalDecision::Accepted)
    }
}

#[derive(Debug, Error)]
pub enum DecisionStoreError {
    #[error("can't read or write local asset licence decisions: {0}")]
    Io(#[from] std::io::Error),
    #[error("local asset licence decisions are malformed: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported local asset decision schema version {0}")]
    UnsupportedSchema(u32),
    #[error("local asset licence decisions contain duplicate key {0:?}")]
    DuplicateKey(DecisionKey),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProvenanceState {
    Unknown,
    Partial,
    Available,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewItem {
    pub asset_id: String,
    pub content_sha256: String,
    pub preview_archive_entry: Option<String>,
    pub source_url: Option<String>,
    pub licence_label: Option<String>,
    pub licence_version: Option<String>,
    pub licence_url: Option<String>,
    pub ue_only: bool,
    pub provenance_state: ProvenanceState,
    key: DecisionKey,
}

impl ReviewItem {
    pub fn from_asset(asset: &AssetLicenceManifestEntry) -> Self {
        let provenance_state = if asset.provenance.is_unknown() {
            ProvenanceState::Unknown
        } else if asset.provenance.source_url.is_some() && asset.provenance.licence.is_some() {
            ProvenanceState::Available
        } else {
            ProvenanceState::Partial
        };
        Self {
            asset_id: asset.asset_id.clone(),
            content_sha256: asset.content_sha256.clone(),
            preview_archive_entry: Some(asset.archive_entry.clone()),
            source_url: asset.provenance.source_url.clone(),
            licence_label: asset
                .provenance
                .licence
                .as_ref()
                .map(|licence| licence.label.clone()),
            licence_version: asset
                .provenance
                .licence
                .as_ref()
                .and_then(|licence| licence.version.clone()),
            licence_url: asset
                .provenance
                .licence
                .as_ref()
                .and_then(|licence| licence.url.clone()),
            ue_only: asset.provenance.ue_only,
            provenance_state,
            key: DecisionKey::from_asset(asset),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetLicenceReview {
    context: ReviewContext,
    items: Vec<ReviewItem>,
    index: usize,
    dismissed: bool,
}

impl AssetLicenceReview {
    pub fn new(
        context: ReviewContext,
        manifest: &AssetLicenceManifest,
        decisions: &LocalAssetDecisions,
    ) -> Option<Self> {
        let items = manifest
            .assets
            .iter()
            .filter(|asset| match context {
                ReviewContext::SenderBeforeShare => decisions
                    .decision_for(&DecisionKey::from_asset(asset))
                    .is_none(),
                ReviewContext::RecipientFirstOpen => decisions
                    .decision_for(&DecisionKey::from_asset(asset))
                    .is_none(),
                ReviewContext::RevisitLocalDecisions => true,
            })
            .map(ReviewItem::from_asset)
            .collect::<Vec<_>>();
        (!items.is_empty()).then_some(Self {
            context,
            items,
            index: 0,
            dismissed: false,
        })
    }

    pub fn context(&self) -> ReviewContext {
        self.context
    }

    pub fn current(&self) -> Option<&ReviewItem> {
        (!self.dismissed)
            .then(|| self.items.get(self.index))
            .flatten()
    }

    pub fn progress(&self) -> (usize, usize) {
        (self.index.min(self.items.len()), self.items.len())
    }

    pub fn open_source_link(&self) -> Option<&str> {
        self.current()?.source_url.as_deref()
    }

    pub fn open_licence_link(&self) -> Option<&str> {
        self.current()?.licence_url.as_deref()
    }

    pub fn accept_current_and_next(&mut self, decisions: &mut LocalAssetDecisions) {
        self.record_current(decisions, LocalDecision::Accepted);
    }

    pub fn decline_current_and_next(&mut self, decisions: &mut LocalAssetDecisions) {
        self.record_current(decisions, LocalDecision::Declined);
    }

    pub fn accept_all(&mut self, decisions: &mut LocalAssetDecisions) {
        for item in &self.items[self.index.min(self.items.len())..] {
            decisions.record(item.key.clone(), LocalDecision::Accepted);
        }
        self.index = self.items.len();
    }

    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }

    pub fn is_dismissed(&self) -> bool {
        self.dismissed
    }

    pub fn is_finished(&self) -> bool {
        !self.dismissed && self.index >= self.items.len()
    }

    pub fn can_complete_share(&self) -> bool {
        self.context == ReviewContext::SenderBeforeShare && self.is_finished()
    }

    fn record_current(&mut self, decisions: &mut LocalAssetDecisions, decision: LocalDecision) {
        if let Some(item) = self.current() {
            decisions.record(item.key.clone(), decision);
            self.index += 1;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewDialogOutcome {
    OpenLink(String),
    DecisionRecorded,
    Completed,
    Dismissed,
}

impl AssetLicenceReview {
    /// Shows the review without reading asset bytes or writing decisions into a home archive.
    pub fn show_dialog(
        &mut self,
        ctx: &egui::Context,
        decisions: &mut LocalAssetDecisions,
    ) -> Option<ReviewDialogOutcome> {
        #[derive(Clone, Copy)]
        enum Action {
            Accept,
            Decline,
            AcceptAll,
        }

        let mut action = None;
        let mut dismiss_requested = false;
        let mut link = None;
        let mut open = true;
        let current = self.current().cloned();
        theme::modal(egui::Id::new("asset_licence_review_dialog"))
            .open(&mut open)
            .show(ctx, |ui| {
                theme::body(ui, |ui| {
                    if theme::title_bar(ui, "Asset Licence Review") {
                        dismiss_requested = true;
                    }
                    let (position, total) = self.progress();
                    theme::label(ui, format!("Asset {} of {total}", position + 1));
                    ui.add_space(8.0);
                    if let Some(item) = current.as_ref() {
                        ui.label(egui::RichText::new(&item.asset_id).strong());
                        ui.label(format!("SHA-256: {}", item.content_sha256));
                        let (preview, _) = theme::viewport_frame(
                            ui,
                            egui::vec2(360.0, 96.0),
                            egui::Sense::hover(),
                        );
                        theme::centered_text(
                            ui,
                            preview,
                            item.preview_archive_entry
                                .as_deref()
                                .map(|entry| format!("Embedded preview: {entry}"))
                                .as_deref()
                                .unwrap_or("Preview unavailable"),
                            theme::palette().label_text,
                        );
                        ui.add_space(8.0);
                        match item.provenance_state {
                            ProvenanceState::Unknown => {
                                theme::label(ui, "Source and licence information unavailable");
                            }
                            ProvenanceState::Partial => {
                                theme::label(ui, "Partial source or licence information");
                            }
                            ProvenanceState::Available => {
                                theme::label(ui, "Source and licence information available");
                            }
                        }
                        if let Some(label) = item.licence_label.as_deref() {
                            let version = item
                                .licence_version
                                .as_deref()
                                .map(|version| format!(" ({version})"))
                                .unwrap_or_default();
                            theme::label(ui, format!("Licence: {label}{version}"));
                        }
                        if item.ue_only {
                            theme::error_label(ui, "UE-only restriction recorded for this asset");
                        }
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    item.source_url.is_some(),
                                    egui::Button::new("Open source"),
                                )
                                .clicked()
                            {
                                link.clone_from(&item.source_url);
                            }
                            if ui
                                .add_enabled(
                                    item.licence_url.is_some(),
                                    egui::Button::new("Open licence"),
                                )
                                .clicked()
                            {
                                link.clone_from(&item.licence_url);
                            }
                        });
                    }
                    theme::footer(
                        ui,
                        |ui| {
                            if theme::button(ui, "Dismiss").clicked() {
                                dismiss_requested = true;
                            }
                        },
                        |ui| {
                            if theme::primary_button(ui, "Accept & next").clicked() {
                                action = Some(Action::Accept);
                            }
                            if theme::button(ui, "Accept all").clicked() {
                                action = Some(Action::AcceptAll);
                            }
                            if theme::button(ui, "Decline").clicked() {
                                action = Some(Action::Decline);
                            }
                        },
                    );
                });
            });
        if !open {
            dismiss_requested = true;
        }
        if let Some(link) = link {
            return Some(ReviewDialogOutcome::OpenLink(link));
        }
        match action {
            Some(Action::Accept) => {
                self.accept_current_and_next(decisions);
                Some(if self.is_finished() {
                    ReviewDialogOutcome::Completed
                } else {
                    ReviewDialogOutcome::DecisionRecorded
                })
            }
            Some(Action::Decline) => {
                self.decline_current_and_next(decisions);
                Some(if self.is_finished() {
                    ReviewDialogOutcome::Completed
                } else {
                    ReviewDialogOutcome::DecisionRecorded
                })
            }
            Some(Action::AcceptAll) => {
                self.accept_all(decisions);
                Some(ReviewDialogOutcome::Completed)
            }
            None if dismiss_requested => {
                self.dismiss();
                Some(ReviewDialogOutcome::Dismissed)
            }
            None => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetLicenceReviewWorkflow {
    decisions: LocalAssetDecisions,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AssetPresentationHomes {
    pub fallback: Home,
    pub unreal: Home,
}

impl AssetLicenceReviewWorkflow {
    pub fn with_decisions(decisions: LocalAssetDecisions) -> Self {
        Self { decisions }
    }

    pub fn decisions(&self) -> &LocalAssetDecisions {
        &self.decisions
    }

    pub fn decisions_mut(&mut self) -> &mut LocalAssetDecisions {
        &mut self.decisions
    }

    pub fn before_share(&self, manifest: &AssetLicenceManifest) -> Option<AssetLicenceReview> {
        AssetLicenceReview::new(ReviewContext::SenderBeforeShare, manifest, &self.decisions)
    }

    pub fn on_received_home(&self, manifest: &AssetLicenceManifest) -> Option<AssetLicenceReview> {
        AssetLicenceReview::new(ReviewContext::RecipientFirstOpen, manifest, &self.decisions)
    }

    pub fn revisit(&self, manifest: &AssetLicenceManifest) -> Option<AssetLicenceReview> {
        AssetLicenceReview::new(
            ReviewContext::RevisitLocalDecisions,
            manifest,
            &self.decisions,
        )
    }

    pub fn presentation_homes(
        &self,
        home: &Home,
        manifest: &AssetLicenceManifest,
    ) -> AssetPresentationHomes {
        let mut fallback = home.clone();
        let mut unreal = home.clone();
        for asset in &manifest.assets {
            let placeholder =
                ContentProperty(sh3d_core::quarantined_asset_locator(&asset.asset_id));
            let available = self.decisions.is_available(asset);

            for presentation in [&mut fallback, &mut unreal] {
                replace_content_locator(
                    presentation,
                    &placeholder.0,
                    &ContentProperty(asset.archive_entry.clone()),
                );
                if !available {
                    replace_content_locator(presentation, &asset.archive_entry, &placeholder);
                }
            }
            if available && asset.provenance.ue_only {
                replace_content_locator(&mut fallback, &asset.archive_entry, &placeholder);
            }
        }
        AssetPresentationHomes { fallback, unreal }
    }

    pub fn unavailable_asset_ids(&self, manifest: &AssetLicenceManifest) -> BTreeSet<String> {
        manifest
            .assets
            .iter()
            .filter(|asset| !self.decisions.is_available(asset))
            .map(|asset| asset.asset_id.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{
        ContentProperty, Home, HomePieceOfFurniture, HomeTexture, ObjectId, Wall,
        is_quarantined_asset_locator,
    };
    use sh3d_io::{
        AssetLicenceIdentity, AssetLicenceManifest, AssetLicenceManifestEntry, AssetProvenance,
    };

    fn manifest(label: Option<&str>, bytes: &[u8]) -> AssetLicenceManifest {
        AssetLicenceManifest::new(vec![AssetLicenceManifestEntry::for_bytes(
            "chair",
            "0",
            bytes,
            AssetProvenance {
                source_url: label.map(|_| "https://example.test/chair".to_owned()),
                licence: label.map(|label| AssetLicenceIdentity {
                    label: label.to_owned(),
                    version: Some("1".to_owned()),
                    url: Some("https://example.test/licence".to_owned()),
                }),
                ..Default::default()
            },
        )])
    }

    fn two_asset_manifest() -> AssetLicenceManifest {
        let mut manifest = manifest(Some("Licence A"), b"chair");
        manifest.assets.push(AssetLicenceManifestEntry::for_bytes(
            "table",
            "1",
            b"table",
            AssetProvenance::default(),
        ));
        manifest
    }

    #[test]
    fn sender_review_blocks_share_until_every_asset_is_explicitly_reviewed() {
        let mut workflow = AssetLicenceReviewWorkflow::default();
        let mut review = workflow.before_share(&two_asset_manifest()).unwrap();

        assert_eq!(review.context(), ReviewContext::SenderBeforeShare);
        assert_eq!(review.current().unwrap().asset_id, "chair");
        assert!(!review.can_complete_share());
        review.accept_current_and_next(workflow.decisions_mut());
        assert_eq!(review.current().unwrap().asset_id, "table");
        review.accept_current_and_next(workflow.decisions_mut());
        assert!(review.can_complete_share());

        let mut declined = AssetLicenceReview::new(
            ReviewContext::SenderBeforeShare,
            &manifest(Some("Licence A"), b"declined"),
            workflow.decisions(),
        )
        .unwrap();
        declined.decline_current_and_next(workflow.decisions_mut());
        assert!(declined.can_complete_share());
    }

    #[test]
    fn sender_can_share_a_reviewed_home_with_declined_assets_quarantined() {
        let manifest = manifest(Some("Licence A"), b"declined");
        let mut workflow = AssetLicenceReviewWorkflow::default();
        let mut review = workflow.before_share(&manifest).unwrap();

        review.decline_current_and_next(workflow.decisions_mut());

        assert!(review.can_complete_share());
        assert!(workflow.before_share(&manifest).is_none());
        assert!(!workflow.decisions().is_available(&manifest.assets[0]));
    }

    #[test]
    fn recipient_first_open_reviews_only_exact_pairs_without_local_decisions() {
        let manifest = manifest(Some("Licence A"), b"chair");
        let mut workflow = AssetLicenceReviewWorkflow::default();
        assert!(workflow.on_received_home(&manifest).is_some());
        let key = DecisionKey::from_asset(&manifest.assets[0]);
        workflow
            .decisions_mut()
            .record(key, LocalDecision::Accepted);
        assert!(workflow.on_received_home(&manifest).is_none());
    }

    #[test]
    fn review_item_exposes_links_preview_and_explicit_unknown_state() {
        let known = ReviewItem::from_asset(&manifest(Some("Licence A"), b"chair").assets[0]);
        assert_eq!(known.preview_archive_entry.as_deref(), Some("0"));
        assert_eq!(
            known.source_url.as_deref(),
            Some("https://example.test/chair")
        );
        assert_eq!(
            known.licence_url.as_deref(),
            Some("https://example.test/licence")
        );
        assert_eq!(known.provenance_state, ProvenanceState::Available);

        let unknown = ReviewItem::from_asset(&manifest(None, b"chair").assets[0]);
        assert_eq!(unknown.provenance_state, ProvenanceState::Unknown);
        assert!(unknown.source_url.is_none());
        assert!(unknown.licence_label.is_none());
    }

    #[test]
    fn links_accept_next_decline_accept_all_and_dismissal_are_explicit() {
        let manifest = two_asset_manifest();
        let mut decisions = LocalAssetDecisions::default();
        let mut review =
            AssetLicenceReview::new(ReviewContext::RecipientFirstOpen, &manifest, &decisions)
                .unwrap();

        assert_eq!(
            review.open_source_link(),
            Some("https://example.test/chair")
        );
        assert_eq!(
            review.open_licence_link(),
            Some("https://example.test/licence")
        );
        review.accept_current_and_next(&mut decisions);
        review.decline_current_and_next(&mut decisions);
        assert!(review.is_finished());
        assert_eq!(
            decisions.decision_for(&DecisionKey::from_asset(&manifest.assets[0])),
            Some(LocalDecision::Accepted)
        );
        assert_eq!(
            decisions.decision_for(&DecisionKey::from_asset(&manifest.assets[1])),
            Some(LocalDecision::Declined)
        );

        let mut decisions = LocalAssetDecisions::default();
        let mut review =
            AssetLicenceReview::new(ReviewContext::RecipientFirstOpen, &manifest, &decisions)
                .unwrap();
        review.accept_all(&mut decisions);
        assert!(review.is_finished());
        assert!(
            manifest
                .assets
                .iter()
                .all(|asset| decisions.is_available(asset))
        );

        let decisions = LocalAssetDecisions::default();
        let mut dismissed =
            AssetLicenceReview::new(ReviewContext::RecipientFirstOpen, &manifest, &decisions)
                .unwrap();
        dismissed.dismiss();
        assert!(dismissed.is_dismissed());
        assert!(
            manifest
                .assets
                .iter()
                .all(|asset| !decisions.is_available(asset))
        );
    }

    #[test]
    fn decisions_are_local_file_state_and_changed_content_or_licence_requires_review() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("asset-licence-decisions.json");
        let original = manifest(Some("Licence A"), b"chair");
        let mut decisions = LocalAssetDecisions::default();
        decisions.record(
            DecisionKey::from_asset(&original.assets[0]),
            LocalDecision::Accepted,
        );
        decisions.save(&path).unwrap();
        let loaded = LocalAssetDecisions::load(&path).unwrap();
        assert!(loaded.is_available(&original.assets[0]));

        let changed_content = manifest(Some("Licence A"), b"changed chair");
        let changed_licence = manifest(Some("Licence B"), b"chair");
        assert!(!loaded.is_available(&changed_content.assets[0]));
        assert!(!loaded.is_available(&changed_licence.assets[0]));
        assert!(
            AssetLicenceReview::new(ReviewContext::RecipientFirstOpen, &changed_content, &loaded,)
                .is_some()
        );
        assert!(
            AssetLicenceReview::new(ReviewContext::RecipientFirstOpen, &changed_licence, &loaded,)
                .is_some()
        );
    }

    #[test]
    fn unavailable_assets_are_placeholders_without_changing_manifest_evidence() {
        let mut manifest = two_asset_manifest();
        manifest.assets[1].provenance.ue_only = true;
        let original_manifest = manifest.clone();
        let mut home = Home::default();
        let mut chair = HomePieceOfFurniture::new("chair", "Chair", 10.0, 10.0, 10.0);
        chair.model = Some(ContentProperty("0".to_owned()));
        let mut table = HomePieceOfFurniture::new("table", "Table", 10.0, 10.0, 10.0);
        table.model = Some(ContentProperty("1".to_owned()));
        home.furniture.extend([chair, table]);

        let workflow = AssetLicenceReviewWorkflow::default();
        let presentations = workflow.presentation_homes(&home, &manifest);

        assert_eq!(
            presentations.fallback.furniture[0]
                .model
                .as_ref()
                .unwrap()
                .0,
            "asset-licence-placeholder:chair"
        );
        assert_eq!(
            presentations.unreal.furniture[1].model.as_ref().unwrap().0,
            "asset-licence-placeholder:table"
        );
        assert_eq!(manifest, original_manifest);
    }

    #[test]
    fn accepted_ue_only_asset_is_real_only_in_unreal_presentation() {
        let mut manifest = manifest(Some("Licence A"), b"chair");
        manifest.assets[0].provenance.ue_only = true;
        let mut home = Home::default();
        let mut chair = HomePieceOfFurniture::new("chair", "Chair", 10.0, 10.0, 10.0);
        chair.model = Some(ContentProperty("0".to_owned()));
        home.furniture.push(chair);
        let mut workflow = AssetLicenceReviewWorkflow::default();
        workflow.decisions_mut().record(
            DecisionKey::from_asset(&manifest.assets[0]),
            LocalDecision::Accepted,
        );

        let presentations = workflow.presentation_homes(&home, &manifest);

        assert_eq!(
            presentations.fallback.furniture[0]
                .model
                .as_ref()
                .unwrap()
                .0,
            "asset-licence-placeholder:chair"
        );
        assert_eq!(
            presentations.unreal.furniture[0].model.as_ref().unwrap().0,
            "0"
        );
    }

    #[test]
    fn accepted_ue_only_wall_texture_is_real_only_in_unreal_presentation() {
        let mut manifest = manifest(Some("Licence A"), b"wall texture");
        manifest.assets[0].provenance.ue_only = true;
        let texture = HomeTexture {
            catalog_id: None,
            name: "Wall".to_owned(),
            creator: None,
            image: ContentProperty("0".to_owned()),
            width: 100.0,
            height: 100.0,
            x_offset: 0.0,
            y_offset: 0.0,
            angle: 0.0,
            scale: 1.0,
            fitting_area: false,
            left_to_right_oriented: true,
        };
        let mut home = Home::default();
        home.walls.push(Wall {
            id: ObjectId::from("wall"),
            properties: BTreeMap::new(),
            x_start: 0.0,
            y_start: 0.0,
            x_end: 100.0,
            y_end: 0.0,
            thickness: 10.0,
            height: None,
            height_at_end: None,
            arc_extent: None,
            level_id: None,
            wall_at_start_id: None,
            wall_at_end_id: None,
            left_side_color: None,
            left_side_texture: Some(texture),
            left_side_shininess: 0.0,
            left_side_baseboard: None,
            right_side_color: None,
            right_side_texture: None,
            right_side_shininess: 0.0,
            right_side_baseboard: None,
            symmetric: false,
            pattern: None,
            top_color: None,
        });
        let mut workflow = AssetLicenceReviewWorkflow::default();
        workflow.decisions_mut().record(
            DecisionKey::from_asset(&manifest.assets[0]),
            LocalDecision::Accepted,
        );

        let presentations = workflow.presentation_homes(&home, &manifest);

        assert!(is_quarantined_asset_locator(
            &presentations.fallback.walls[0]
                .left_side_texture
                .as_ref()
                .unwrap()
                .image
                .0
        ));
        assert_eq!(
            presentations.unreal.walls[0]
                .left_side_texture
                .as_ref()
                .unwrap()
                .image
                .0,
            "0"
        );
    }

    #[test]
    fn revisiting_review_can_reverse_accepted_and_declined_decisions() {
        let manifest = two_asset_manifest();
        let mut workflow = AssetLicenceReviewWorkflow::default();
        workflow.decisions_mut().record(
            DecisionKey::from_asset(&manifest.assets[0]),
            LocalDecision::Accepted,
        );
        workflow.decisions_mut().record(
            DecisionKey::from_asset(&manifest.assets[1]),
            LocalDecision::Declined,
        );

        let mut review = workflow.revisit(&manifest).unwrap();
        assert_eq!(review.context(), ReviewContext::RevisitLocalDecisions);
        assert_eq!(review.current().unwrap().asset_id, "chair");
        review.decline_current_and_next(workflow.decisions_mut());
        assert_eq!(review.current().unwrap().asset_id, "table");
        review.accept_current_and_next(workflow.decisions_mut());

        assert_eq!(
            workflow
                .decisions()
                .decision_for(&DecisionKey::from_asset(&manifest.assets[0])),
            Some(LocalDecision::Declined)
        );
        assert_eq!(
            workflow
                .decisions()
                .decision_for(&DecisionKey::from_asset(&manifest.assets[1])),
            Some(LocalDecision::Accepted)
        );
    }
}
