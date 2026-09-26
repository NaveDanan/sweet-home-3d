use crate::{ActionId, ActionStates};
use sh3d_core::{BackgroundImage, ContentProperty, Home, ObjectId};
use sh3d_undo::{ContextEdit, ContextUndoHistory};

pub const BACKGROUND_IMAGE_UNDO_IMPORT_KEY: &str =
    "BackgroundImageWizardController.undoImportBackgroundImageName";
pub const BACKGROUND_IMAGE_UNDO_MODIFY_KEY: &str =
    "BackgroundImageWizardController.undoModifyBackgroundImageName";
pub const BACKGROUND_IMAGE_UNDO_DELETE_KEY: &str = "HomeController.undoDeleteBackgroundImageName";
pub const BACKGROUND_IMAGE_UNDO_HIDE_KEY: &str = "HomeController.undoHideBackgroundImageName";
pub const BACKGROUND_IMAGE_UNDO_SHOW_KEY: &str = "HomeController.undoShowBackgroundImageName";
pub const LARGE_BACKGROUND_IMAGE_PIXEL_THRESHOLD: u64 = 10_000_000;
pub const REDUCED_BACKGROUND_IMAGE_MAX_PIXELS: u64 = 8_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundImageOwner {
    Home,
    Level(ObjectId),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BackgroundImageRotation {
    #[default]
    None,
    Clockwise90,
    HalfTurn,
    CounterClockwise90,
}

impl BackgroundImageRotation {
    pub fn oriented_dimensions(self, width: u32, height: u32) -> ImagePixelDimensions {
        match self {
            Self::None | Self::HalfTurn => ImagePixelDimensions { width, height },
            Self::Clockwise90 | Self::CounterClockwise90 => ImagePixelDimensions {
                width: height,
                height: width,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImagePixelDimensions {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LargeBackgroundImageChoice {
    Reduce,
    KeepUnchanged,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundImageLoadDecision {
    Accept(ImagePixelDimensions),
    ReduceTo(ImagePixelDimensions),
    Cancel,
}

/// Computes the exact large-image branch used by the Swing loader. The caller
/// remains responsible for resizing and copying the content bytes.
pub fn background_image_load_decision(
    dimensions: ImagePixelDimensions,
    choice: LargeBackgroundImageChoice,
) -> Result<BackgroundImageLoadDecision, BackgroundImageControllerError> {
    validate_dimensions(dimensions)?;
    let pixels = u64::from(dimensions.width) * u64::from(dimensions.height);
    if pixels <= LARGE_BACKGROUND_IMAGE_PIXEL_THRESHOLD {
        return Ok(BackgroundImageLoadDecision::Accept(dimensions));
    }
    match choice {
        LargeBackgroundImageChoice::KeepUnchanged => {
            Ok(BackgroundImageLoadDecision::Accept(dimensions))
        }
        LargeBackgroundImageChoice::Cancel => Ok(BackgroundImageLoadDecision::Cancel),
        LargeBackgroundImageChoice::Reduce => {
            let factor = (REDUCED_BACKGROUND_IMAGE_MAX_PIXELS as f32 / pixels as f32).sqrt();
            Ok(BackgroundImageLoadDecision::ReduceTo(
                ImagePixelDimensions {
                    width: (dimensions.width as f32 * factor).round() as u32,
                    height: (dimensions.height as f32 * factor).round() as u32,
                },
            ))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedBackgroundImage {
    /// Content after the caller / content manager applied `rotation`.
    pub image: ContentProperty,
    /// Dimensions of the unrotated decoded source.
    pub source_dimensions: ImagePixelDimensions,
    pub rotation: BackgroundImageRotation,
}

impl LoadedBackgroundImage {
    pub fn oriented_dimensions(&self) -> ImagePixelDimensions {
        self.rotation
            .oriented_dimensions(self.source_dimensions.width, self.source_dimensions.height)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BackgroundImageWizardStep {
    #[default]
    Choice,
    Scale,
    Origin,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BackgroundImageControllerError {
    InvalidPixelDimensions,
    ImageRequired,
    ScaleDistanceRequired,
    OwnerUnavailable(BackgroundImageOwner),
}

impl std::fmt::Display for BackgroundImageControllerError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPixelDimensions => {
                formatter.write_str("background image dimensions must be non-zero")
            }
            Self::ImageRequired => formatter.write_str("a background image must be loaded"),
            Self::ScaleDistanceRequired => {
                formatter.write_str("a background image scale distance must be set")
            }
            Self::OwnerUnavailable(owner) => {
                write!(formatter, "background image owner {owner:?} is unavailable")
            }
        }
    }
}

impl std::error::Error for BackgroundImageControllerError {}

/// UI-independent state of Java's three-step background-image wizard.
pub struct BackgroundImageWizardController {
    owner: BackgroundImageOwner,
    old_image: Option<BackgroundImage>,
    reference_image: Option<BackgroundImage>,
    step: BackgroundImageWizardStep,
    image: Option<ContentProperty>,
    dimensions: Option<ImagePixelDimensions>,
    rotation: BackgroundImageRotation,
    scale_distance: Option<f32>,
    scale_distance_points: [[f32; 2]; 2],
    origin: [f32; 2],
}

impl BackgroundImageWizardController {
    pub fn new(home: &Home) -> Self {
        let owner = selected_owner(home);
        let old_image = owned_image(home, &owner).cloned();
        let reference_image = match &owner {
            BackgroundImageOwner::Home => None,
            BackgroundImageOwner::Level(id) => reference_background_image(home, id).cloned(),
        };
        Self {
            owner,
            old_image,
            reference_image,
            step: BackgroundImageWizardStep::Choice,
            image: None,
            dimensions: None,
            rotation: BackgroundImageRotation::None,
            scale_distance: None,
            scale_distance_points: [[0.0, 0.0], [0.0, 0.0]],
            origin: [0.0, 0.0],
        }
    }

    pub fn owner(&self) -> &BackgroundImageOwner {
        &self.owner
    }

    pub fn old_image(&self) -> Option<&BackgroundImage> {
        self.old_image.as_ref()
    }

    pub fn reference_image(&self) -> Option<&BackgroundImage> {
        self.reference_image.as_ref()
    }

    pub fn step(&self) -> BackgroundImageWizardStep {
        self.step
    }

    pub fn image(&self) -> Option<&ContentProperty> {
        self.image.as_ref()
    }

    pub fn dimensions(&self) -> Option<ImagePixelDimensions> {
        self.dimensions
    }

    pub fn rotation(&self) -> BackgroundImageRotation {
        self.rotation
    }

    pub fn scale_distance(&self) -> Option<f32> {
        self.scale_distance
    }

    pub fn scale_distance_points(&self) -> [[f32; 2]; 2] {
        self.scale_distance_points
    }

    pub fn origin(&self) -> [f32; 2] {
        self.origin
    }

    /// Applies the values of an existing image after its content decoded
    /// successfully in the view/content-manager layer.
    pub fn load_existing_image(
        &mut self,
        dimensions: ImagePixelDimensions,
    ) -> Result<(), BackgroundImageControllerError> {
        validate_dimensions(dimensions)?;
        let image = self
            .old_image
            .as_ref()
            .ok_or(BackgroundImageControllerError::ImageRequired)?;
        self.image = Some(image.image.clone());
        self.dimensions = Some(dimensions);
        self.rotation = BackgroundImageRotation::None;
        self.scale_distance = Some(image.scale_distance);
        self.scale_distance_points = [
            [image.scale_distance_x_start, image.scale_distance_y_start],
            [image.scale_distance_x_end, image.scale_distance_y_end],
        ];
        self.origin = [image.x_origin, image.y_origin];
        Ok(())
    }

    /// Accepts successfully decoded (and, when requested, physically rotated)
    /// image content. Reference calibration is copied only when all four points
    /// fit inside the oriented dimensions, exactly as the Swing implementation.
    pub fn load_new_image(
        &mut self,
        loaded: LoadedBackgroundImage,
    ) -> Result<(), BackgroundImageControllerError> {
        validate_dimensions(loaded.source_dimensions)?;
        let dimensions = loaded.oriented_dimensions();
        self.image = Some(loaded.image);
        self.dimensions = Some(dimensions);
        self.rotation = loaded.rotation;
        if let Some(reference) = self.reference_image.as_ref().filter(|image| {
            image.scale_distance_x_start < dimensions.width as f32
                && image.scale_distance_x_end < dimensions.width as f32
                && image.scale_distance_y_start < dimensions.height as f32
                && image.scale_distance_y_end < dimensions.height as f32
        }) {
            self.scale_distance = Some(reference.scale_distance);
            self.scale_distance_points = [
                [
                    reference.scale_distance_x_start,
                    reference.scale_distance_y_start,
                ],
                [
                    reference.scale_distance_x_end,
                    reference.scale_distance_y_end,
                ],
            ];
            self.origin = [reference.x_origin, reference.y_origin];
        } else {
            self.scale_distance = None;
            self.scale_distance_points = [
                [
                    dimensions.width as f32 * 0.1,
                    dimensions.height as f32 / 2.0,
                ],
                [
                    dimensions.width as f32 * 0.9,
                    dimensions.height as f32 / 2.0,
                ],
            ];
            self.origin = [0.0, 0.0];
        }
        Ok(())
    }

    pub fn clear_loaded_image(&mut self) {
        self.image = None;
        self.dimensions = None;
    }

    pub fn set_scale_distance(&mut self, scale_distance: Option<f32>) {
        self.scale_distance = scale_distance;
    }

    pub fn set_scale_distance_points(&mut self, points: [[f32; 2]; 2]) {
        self.scale_distance_points = points;
    }

    pub fn set_origin(&mut self, x_origin: f32, y_origin: f32) {
        self.origin = [x_origin, y_origin];
    }

    /// Converts a pixel in the decoded image to plan coordinates and rounds to
    /// the tenth-centimeter precision used by the Java origin preview.
    pub fn set_origin_from_image_pixel(
        &mut self,
        pixel_x: f32,
        pixel_y: f32,
    ) -> Result<[f32; 2], BackgroundImageControllerError> {
        let scale = self.calibrated_scale()?;
        let origin = [
            (pixel_x * scale * 10.0).round() / 10.0,
            (pixel_y * scale * 10.0).round() / 10.0,
        ];
        self.origin = origin;
        Ok(origin)
    }

    pub fn calibrated_scale(&self) -> Result<f32, BackgroundImageControllerError> {
        let distance = self
            .scale_distance
            .ok_or(BackgroundImageControllerError::ScaleDistanceRequired)?;
        Ok(BackgroundImage::scale_for(
            distance,
            self.scale_distance_points[0][0],
            self.scale_distance_points[0][1],
            self.scale_distance_points[1][0],
            self.scale_distance_points[1][1],
        ))
    }

    pub fn can_go_next(&self) -> bool {
        match self.step {
            BackgroundImageWizardStep::Choice => self.image.is_some(),
            BackgroundImageWizardStep::Scale => self.scale_distance.is_some(),
            BackgroundImageWizardStep::Origin => true,
        }
    }

    pub fn go_next(&mut self) -> bool {
        if !self.can_go_next() {
            return false;
        }
        self.step = match self.step {
            BackgroundImageWizardStep::Choice => BackgroundImageWizardStep::Scale,
            BackgroundImageWizardStep::Scale => BackgroundImageWizardStep::Origin,
            BackgroundImageWizardStep::Origin => return false,
        };
        true
    }

    pub fn go_back(&mut self) -> bool {
        self.step = match self.step {
            BackgroundImageWizardStep::Choice => return false,
            BackgroundImageWizardStep::Scale => BackgroundImageWizardStep::Choice,
            BackgroundImageWizardStep::Origin => BackgroundImageWizardStep::Scale,
        };
        true
    }

    pub fn finish(
        &self,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<(), BackgroundImageControllerError> {
        let image = self
            .image
            .clone()
            .ok_or(BackgroundImageControllerError::ImageRequired)?;
        let scale_distance = self
            .scale_distance
            .ok_or(BackgroundImageControllerError::ScaleDistanceRequired)?;
        ensure_owner(home, &self.owner)?;
        let new_image = BackgroundImage {
            image,
            scale_distance,
            scale_distance_x_start: self.scale_distance_points[0][0],
            scale_distance_y_start: self.scale_distance_points[0][1],
            scale_distance_x_end: self.scale_distance_points[1][0],
            scale_distance_y_end: self.scale_distance_points[1][1],
            x_origin: self.origin[0],
            y_origin: self.origin[1],
            // The 8-argument Java constructor always makes imports and
            // modifications visible, even if the old image was hidden.
            visible: true,
        };
        set_owned_image(home, &self.owner, Some(new_image.clone()));
        home.modified = true;
        history.post_edit(BackgroundImageEdit::new(
            self.owner.clone(),
            self.old_image.clone(),
            Some(new_image),
            if self.old_image.is_none() {
                BACKGROUND_IMAGE_UNDO_IMPORT_KEY
            } else {
                BACKGROUND_IMAGE_UNDO_MODIFY_KEY
            },
        ));
        Ok(())
    }
}

pub struct BackgroundImageEditController;

impl BackgroundImageEditController {
    pub fn delete(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<bool, BackgroundImageControllerError> {
        let owner = selected_owner(home);
        ensure_owner(home, &owner)?;
        let Some(old_image) = owned_image(home, &owner).cloned() else {
            return Ok(false);
        };
        set_owned_image(home, &owner, None);
        home.modified = true;
        history.post_edit(BackgroundImageEdit::new(
            owner,
            Some(old_image),
            None,
            BACKGROUND_IMAGE_UNDO_DELETE_KEY,
        ));
        Ok(true)
    }

    pub fn set_visible(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        visible: bool,
    ) -> Result<bool, BackgroundImageControllerError> {
        let owner = selected_owner(home);
        ensure_owner(home, &owner)?;
        let Some(old_image) = owned_image(home, &owner).cloned() else {
            return Ok(false);
        };
        if old_image.visible == visible {
            return Ok(false);
        }
        let mut new_image = old_image.clone();
        new_image.visible = visible;
        set_owned_image(home, &owner, Some(new_image.clone()));
        home.modified = true;
        history.post_edit(BackgroundImageEdit::new(
            owner,
            Some(old_image),
            Some(new_image),
            if visible {
                BACKGROUND_IMAGE_UNDO_SHOW_KEY
            } else {
                BACKGROUND_IMAGE_UNDO_HIDE_KEY
            },
        ));
        Ok(true)
    }
}

pub struct BackgroundImageActionStateCoordinator;

impl BackgroundImageActionStateCoordinator {
    pub fn synchronize(home: &Home, states: &mut ActionStates) {
        let owner = selected_owner(home);
        let background_image = owned_image(home, &owner);
        let owner_viewable = match &owner {
            BackgroundImageOwner::Home => true,
            BackgroundImageOwner::Level(id) => home
                .levels
                .iter()
                .find(|level| &level.id == id)
                .is_some_and(|level| level.viewable),
        };
        let has_action_image = background_image.is_some() && owner_viewable;
        states.set_enabled(ActionId::IMPORT_BACKGROUND_IMAGE, !has_action_image);
        states.set_enabled(ActionId::MODIFY_BACKGROUND_IMAGE, has_action_image);
        states.set_enabled(
            ActionId::HIDE_BACKGROUND_IMAGE,
            has_action_image && background_image.is_some_and(|image| image.visible),
        );
        states.set_enabled(
            ActionId::SHOW_BACKGROUND_IMAGE,
            has_action_image && background_image.is_some_and(|image| !image.visible),
        );
        states.set_enabled(ActionId::DELETE_BACKGROUND_IMAGE, has_action_image);
    }
}

fn validate_dimensions(
    dimensions: ImagePixelDimensions,
) -> Result<(), BackgroundImageControllerError> {
    if dimensions.width == 0 || dimensions.height == 0 {
        Err(BackgroundImageControllerError::InvalidPixelDimensions)
    } else {
        Ok(())
    }
}

fn selected_owner(home: &Home) -> BackgroundImageOwner {
    home.selected_level_id
        .clone()
        .map_or(BackgroundImageOwner::Home, BackgroundImageOwner::Level)
}

fn reference_background_image<'a>(
    home: &'a Home,
    selected_id: &ObjectId,
) -> Option<&'a BackgroundImage> {
    let selected_index = home
        .levels
        .iter()
        .position(|level| &level.id == selected_id)?;
    home.levels[..selected_index]
        .iter()
        .rev()
        .find_map(|level| level.background_image.as_ref())
        .or_else(|| {
            home.levels[selected_index + 1..]
                .iter()
                .find_map(|level| level.background_image.as_ref())
        })
}

fn ensure_owner(
    home: &Home,
    owner: &BackgroundImageOwner,
) -> Result<(), BackgroundImageControllerError> {
    match owner {
        BackgroundImageOwner::Home => Ok(()),
        BackgroundImageOwner::Level(id) if home.levels.iter().any(|level| &level.id == id) => {
            Ok(())
        }
        BackgroundImageOwner::Level(_) => Err(BackgroundImageControllerError::OwnerUnavailable(
            owner.clone(),
        )),
    }
}

fn owned_image<'a>(home: &'a Home, owner: &BackgroundImageOwner) -> Option<&'a BackgroundImage> {
    match owner {
        BackgroundImageOwner::Home => home.background_image.as_ref(),
        BackgroundImageOwner::Level(id) => home
            .levels
            .iter()
            .find(|level| &level.id == id)
            .and_then(|level| level.background_image.as_ref()),
    }
}

fn set_owned_image(home: &mut Home, owner: &BackgroundImageOwner, image: Option<BackgroundImage>) {
    match owner {
        BackgroundImageOwner::Home => home.background_image = image,
        BackgroundImageOwner::Level(id) => {
            if let Some(level) = home.levels.iter_mut().find(|level| &level.id == id) {
                level.background_image = image;
            }
        }
    }
}

struct BackgroundImageEdit {
    owner: BackgroundImageOwner,
    before: Option<BackgroundImage>,
    after: Option<BackgroundImage>,
    presentation_key: &'static str,
}

impl BackgroundImageEdit {
    fn new(
        owner: BackgroundImageOwner,
        before: Option<BackgroundImage>,
        after: Option<BackgroundImage>,
        presentation_key: &'static str,
    ) -> Self {
        Self {
            owner,
            before,
            after,
            presentation_key,
        }
    }

    fn apply(home: &mut Home, owner: &BackgroundImageOwner, image: Option<BackgroundImage>) {
        home.selected_level_id = match owner {
            BackgroundImageOwner::Home => None,
            BackgroundImageOwner::Level(id) => Some(id.clone()),
        };
        set_owned_image(home, owner, image);
        home.modified = true;
    }
}

impl ContextEdit<Home> for BackgroundImageEdit {
    fn undo(&mut self, home: &mut Home) {
        Self::apply(home, &self.owner, self.before.clone());
    }

    fn redo(&mut self, home: &mut Home) {
        Self::apply(home, &self.owner, self.after.clone());
    }

    fn presentation_key(&self) -> &str {
        self.presentation_key
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_io::{read_home, read_home_xml};
    use std::fs::File;
    use std::io::{BufReader, Cursor};
    use std::path::{Path, PathBuf};

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn read_source(path: impl AsRef<Path>) -> String {
        String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned()
    }

    fn official_home() -> Home {
        let path = repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/homeTest.xml",
        );
        read_home_xml(BufReader::new(File::open(path).unwrap()))
            .unwrap()
            .home
    }

    fn official_multilevel_home() -> Home {
        let path = repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources/examples/2BedroomHouseWithBasement.xml",
        );
        read_home_xml(BufReader::new(File::open(path).unwrap()))
            .unwrap()
            .home
    }

    fn image(name: &str, visible: bool) -> BackgroundImage {
        BackgroundImage {
            image: ContentProperty(name.into()),
            scale_distance: 400.0,
            scale_distance_x_start: 10.0,
            scale_distance_y_start: 20.0,
            scale_distance_x_end: 210.0,
            scale_distance_y_end: 20.0,
            x_origin: -25.0,
            y_origin: 75.0,
            visible,
        }
    }

    fn loaded(
        name: &str,
        width: u32,
        height: u32,
        rotation: BackgroundImageRotation,
    ) -> LoadedBackgroundImage {
        LoadedBackgroundImage {
            image: ContentProperty(name.into()),
            source_dimensions: ImagePixelDimensions { width, height },
            rotation,
        }
    }

    #[test]
    fn official_home_import_uses_rotated_dimensions_calibration_origin_and_one_undo() {
        let mut home = official_home();
        let selected = vec![home.furniture[0].id.clone(), home.walls[0].id.clone()];
        home.set_selected_items(selected.clone());
        let mut wizard = BackgroundImageWizardController::new(&home);
        assert_eq!(wizard.owner(), &BackgroundImageOwner::Home);
        assert_eq!(wizard.step(), BackgroundImageWizardStep::Choice);
        assert!(!wizard.can_go_next());
        assert_eq!(
            wizard.load_new_image(loaded(
                "temporary:rotated-plan.png",
                100,
                200,
                BackgroundImageRotation::Clockwise90,
            )),
            Ok(())
        );
        assert_eq!(
            wizard.dimensions(),
            Some(ImagePixelDimensions {
                width: 200,
                height: 100
            })
        );
        assert_eq!(
            wizard.scale_distance_points(),
            [[20.0, 50.0], [180.0, 50.0]]
        );
        assert_eq!(wizard.scale_distance(), None);
        assert!(wizard.go_next());
        assert_eq!(wizard.step(), BackgroundImageWizardStep::Scale);
        assert!(!wizard.can_go_next());
        wizard.set_scale_distance(Some(320.0));
        assert_eq!(wizard.calibrated_scale().unwrap(), 2.0);
        assert_eq!(
            wizard.set_origin_from_image_pixel(12.34, 27.26).unwrap(),
            [24.7, 54.5]
        );
        assert!(wizard.go_next());
        assert_eq!(wizard.step(), BackgroundImageWizardStep::Origin);

        let mut history = ContextUndoHistory::new();
        wizard.finish(&mut home, &mut history).unwrap();
        let imported = home.background_image.clone().unwrap();
        assert!(home.modified);
        assert_eq!(imported.image.0, "temporary:rotated-plan.png");
        assert_eq!(imported.scale(), 2.0);
        assert_eq!([imported.x_origin, imported.y_origin], [24.7, 54.5]);
        assert!(imported.visible);
        assert_eq!(home.selected_item_ids(), selected);
        assert_eq!(history.past_len(), 1);
        assert_eq!(
            history.undo_presentation_key(),
            Some(BACKGROUND_IMAGE_UNDO_IMPORT_KEY)
        );

        home.selected_level_id = Some("detached-selection-for-undo-check".into());
        history.undo(&mut home).unwrap();
        assert!(home.background_image.is_none());
        assert!(home.modified);
        assert!(home.selected_level_id.is_none());
        assert_eq!(home.selected_item_ids(), selected);
        history.redo(&mut home).unwrap();
        assert_eq!(home.background_image, Some(imported));
        assert!(home.selected_level_id.is_none());
    }

    #[test]
    fn multilevel_modify_uses_nearest_lower_reference_and_restores_owner_selection() {
        let mut home = official_multilevel_home();
        assert!(home.levels.len() >= 3);
        let target_index = 1;
        let lower_reference = image("archive:lower.png", true);
        let upper_reference = image("archive:upper.png", true);
        home.levels[target_index - 1].background_image = Some(lower_reference.clone());
        home.levels[target_index + 1].background_image = Some(upper_reference);
        let old_image = image("archive:old-hidden.png", false);
        home.levels[target_index].background_image = Some(old_image.clone());
        let target_id = home.levels[target_index].id.clone();
        home.selected_level_id = Some(target_id.clone());
        let selected = vec![home.furniture[0].id.clone()];
        home.set_selected_items(selected.clone());

        let mut wizard = BackgroundImageWizardController::new(&home);
        assert_eq!(wizard.reference_image(), Some(&lower_reference));
        wizard
            .load_new_image(loaded(
                "temporary:replacement.png",
                500,
                300,
                BackgroundImageRotation::None,
            ))
            .unwrap();
        assert_eq!(
            wizard.scale_distance(),
            Some(lower_reference.scale_distance)
        );
        assert_eq!(
            wizard.scale_distance_points(),
            [
                [
                    lower_reference.scale_distance_x_start,
                    lower_reference.scale_distance_y_start
                ],
                [
                    lower_reference.scale_distance_x_end,
                    lower_reference.scale_distance_y_end
                ]
            ]
        );
        assert_eq!(
            wizard.origin(),
            [lower_reference.x_origin, lower_reference.y_origin]
        );
        let mut history = ContextUndoHistory::new();
        wizard.finish(&mut home, &mut history).unwrap();
        let replacement = home.levels[target_index].background_image.clone().unwrap();
        assert!(
            replacement.visible,
            "modifying a hidden image makes it visible"
        );
        assert_eq!(home.background_image, None);
        assert_eq!(
            history.undo_presentation_key(),
            Some(BACKGROUND_IMAGE_UNDO_MODIFY_KEY)
        );

        home.selected_level_id = Some(home.levels[0].id.clone());
        history.undo(&mut home).unwrap();
        assert_eq!(home.selected_level_id.as_ref(), Some(&target_id));
        assert_eq!(home.levels[target_index].background_image, Some(old_image));
        assert_eq!(home.selected_item_ids(), selected);
        history.redo(&mut home).unwrap();
        assert_eq!(
            home.levels[target_index].background_image,
            Some(replacement)
        );
    }

    #[test]
    fn new_image_defaults_when_reference_does_not_fit_and_rejects_bad_dimensions() {
        let mut home = official_multilevel_home();
        let target_index = 1;
        home.levels[target_index - 1].background_image = Some(image("archive:reference.png", true));
        home.selected_level_id = Some(home.levels[target_index].id.clone());
        let mut wizard = BackgroundImageWizardController::new(&home);

        assert_eq!(
            wizard.load_new_image(loaded(
                "temporary:invalid.png",
                0,
                100,
                BackgroundImageRotation::None
            )),
            Err(BackgroundImageControllerError::InvalidPixelDimensions)
        );
        wizard
            .load_new_image(loaded(
                "temporary:small.png",
                100,
                50,
                BackgroundImageRotation::HalfTurn,
            ))
            .unwrap();
        assert_eq!(wizard.scale_distance(), None);
        assert_eq!(wizard.scale_distance_points(), [[10.0, 25.0], [90.0, 25.0]]);
        assert_eq!(wizard.origin(), [0.0, 0.0]);
        assert_eq!(
            BackgroundImageRotation::CounterClockwise90.oriented_dimensions(640, 480),
            ImagePixelDimensions {
                width: 480,
                height: 640
            }
        );
        assert_eq!(
            background_image_load_decision(
                ImagePixelDimensions {
                    width: 4_000,
                    height: 3_000,
                },
                LargeBackgroundImageChoice::Reduce,
            )
            .unwrap(),
            BackgroundImageLoadDecision::ReduceTo(ImagePixelDimensions {
                width: 3_266,
                height: 2_449,
            })
        );
        assert_eq!(
            background_image_load_decision(
                ImagePixelDimensions {
                    width: 4_000,
                    height: 3_000,
                },
                LargeBackgroundImageChoice::Cancel,
            )
            .unwrap(),
            BackgroundImageLoadDecision::Cancel
        );
    }

    #[test]
    fn existing_image_initialization_and_wizard_validation_match_step_rules() {
        let mut home = official_home();
        let existing = image("archive:existing.png", false);
        home.background_image = Some(existing.clone());
        let mut wizard = BackgroundImageWizardController::new(&home);
        assert_eq!(
            wizard.finish(&mut home, &mut ContextUndoHistory::new()),
            Err(BackgroundImageControllerError::ImageRequired)
        );
        wizard
            .load_existing_image(ImagePixelDimensions {
                width: 1_000,
                height: 800,
            })
            .unwrap();
        assert_eq!(wizard.image(), Some(&existing.image));
        assert_eq!(wizard.scale_distance(), Some(existing.scale_distance));
        assert_eq!(wizard.origin(), [existing.x_origin, existing.y_origin]);
        assert!(wizard.go_next());
        assert!(wizard.go_next());
        assert!(!wizard.go_next());
        assert!(wizard.go_back());
        assert!(wizard.go_back());
        assert!(!wizard.go_back());
        wizard.clear_loaded_image();
        assert!(!wizard.can_go_next());
    }

    #[test]
    fn visibility_delete_and_action_states_are_owner_scoped_and_undoable() {
        let mut home = official_multilevel_home();
        let level_index = 0;
        let level_id = home.levels[level_index].id.clone();
        home.selected_level_id = Some(level_id.clone());
        let original = image("archive:level.png", true);
        home.levels[level_index].background_image = Some(original.clone());
        home.background_image = Some(image("archive:home.png", true));
        let mut history = ContextUndoHistory::new();
        let mut states = ActionStates::new();

        BackgroundImageActionStateCoordinator::synchronize(&home, &mut states);
        assert!(!states[ActionId::IMPORT_BACKGROUND_IMAGE].enabled);
        assert!(states[ActionId::MODIFY_BACKGROUND_IMAGE].enabled);
        assert!(states[ActionId::HIDE_BACKGROUND_IMAGE].enabled);
        assert!(!states[ActionId::SHOW_BACKGROUND_IMAGE].enabled);
        assert!(states[ActionId::DELETE_BACKGROUND_IMAGE].enabled);

        assert!(
            BackgroundImageEditController::set_visible(&mut home, &mut history, false).unwrap()
        );
        assert_eq!(
            history.undo_presentation_key(),
            Some(BACKGROUND_IMAGE_UNDO_HIDE_KEY)
        );
        assert!(
            !home.levels[level_index]
                .background_image
                .as_ref()
                .unwrap()
                .visible
        );
        assert!(home.background_image.as_ref().unwrap().visible);
        history.undo(&mut home).unwrap();
        assert_eq!(
            home.levels[level_index].background_image,
            Some(original.clone())
        );
        history.redo(&mut home).unwrap();
        assert!(
            !home.levels[level_index]
                .background_image
                .as_ref()
                .unwrap()
                .visible
        );

        assert!(BackgroundImageEditController::set_visible(&mut home, &mut history, true).unwrap());
        assert_eq!(
            history.undo_presentation_key(),
            Some(BACKGROUND_IMAGE_UNDO_SHOW_KEY)
        );
        assert!(BackgroundImageEditController::delete(&mut home, &mut history).unwrap());
        assert_eq!(
            history.undo_presentation_key(),
            Some(BACKGROUND_IMAGE_UNDO_DELETE_KEY)
        );
        assert!(home.levels[level_index].background_image.is_none());
        history.undo(&mut home).unwrap();
        assert_eq!(home.selected_level_id.as_ref(), Some(&level_id));
        assert_eq!(home.levels[level_index].background_image, Some(original));

        home.levels[level_index].viewable = false;
        BackgroundImageActionStateCoordinator::synchronize(&home, &mut states);
        assert!(states[ActionId::IMPORT_BACKGROUND_IMAGE].enabled);
        assert!(!states[ActionId::MODIFY_BACKGROUND_IMAGE].enabled);
        assert!(!states[ActionId::DELETE_BACKGROUND_IMAGE].enabled);
    }

    #[test]
    fn source_contract_pins_wizard_reference_defaults_finish_and_home_actions() {
        let source_root = repository_root()
            .join("sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d");
        let wizard =
            read_source(source_root.join("viewcontroller/BackgroundImageWizardController.java"));
        for fragment in [
            "for (int i = levelIndex - 1; i >= 0 && this.referenceBackgroundImage == null; i--)",
            "for (int i = levelIndex + 1; i < levels.size() && this.referenceBackgroundImage == null; i++)",
            "BackgroundImage oldImage = selectedLevel != null",
            "BackgroundImage image = new BackgroundImage(getImage()",
            "this.home.setSelectedLevel(this.level)",
            "? \"undoImportBackgroundImageName\"",
            ": \"undoModifyBackgroundImageName\"",
            "setNextStepEnabled(getImage() != null)",
            "setNextStepEnabled(getScaleDistance() != null)",
        ] {
            assert!(wizard.contains(fragment), "missing {fragment}");
        }
        let steps = read_source(source_root.join("swing/BackgroundImageWizardStepsPanel.java"));
        for fragment in [
            "referenceBackgroundImage.getScaleDistanceXStart() < readImage.getWidth()",
            "float scaleDistanceXStart = readImage.getWidth() * 0.1f",
            "float scaleDistanceYStart = readImage.getHeight() / 2f",
            "float scaleDistanceXEnd = readImage.getWidth() * 0.9f",
            "Math.round((point.getX() - translation.x) / rescale * 10) / 10.f",
            "LARGE_IMAGE_PIXEL_COUNT_THRESHOLD = 10000000",
            "LARGE_IMAGE_MAX_PIXEL_COUNT = 8000000",
        ] {
            assert!(steps.contains(fragment), "missing {fragment}");
        }
        let home_controller = read_source(source_root.join("viewcontroller/HomeController.java"));
        for fragment in [
            "undoHideBackgroundImageName",
            "undoShowBackgroundImageName",
            "undoDeleteBackgroundImageName",
            "selectedLevel == null || selectedLevel.isViewable()",
        ] {
            assert!(home_controller.contains(fragment), "missing {fragment}");
        }
        let model = read_source(source_root.join("model/BackgroundImage.java"));
        assert!(model.contains("/ Point2D.distance"));
    }

    #[test]
    fn immutable_real_project_background_workflow_is_memory_only() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.is_file() {
            return;
        }
        let bytes = std::fs::read(path).unwrap();
        let mut home = read_home(Cursor::new(&bytes)).unwrap().home;
        home.selected_level_id = None;
        let mut wizard = BackgroundImageWizardController::new(&home);
        if home.background_image.is_some() {
            wizard
                .load_existing_image(ImagePixelDimensions {
                    width: 4_096,
                    height: 4_096,
                })
                .unwrap();
            wizard.set_origin(123.4, -56.7);
        } else {
            wizard
                .load_new_image(loaded(
                    "temporary:real-project-test.png",
                    1_000,
                    800,
                    BackgroundImageRotation::None,
                ))
                .unwrap();
            wizard.set_scale_distance(Some(800.0));
        }
        let before = home.background_image.clone();
        let mut history = ContextUndoHistory::new();
        wizard.finish(&mut home, &mut history).unwrap();
        history.undo(&mut home).unwrap();
        assert_eq!(home.background_image, before);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}
