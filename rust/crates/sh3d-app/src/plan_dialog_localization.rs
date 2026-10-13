use std::collections::BTreeMap;
use std::path::Path;

use sh3d_catalog::PreferenceLengthUnit;
use sh3d_i18n::{
    ActionStrings, FormatArg, I18nCatalog, I18nError, I18nLimits, KeyStroke, LabelPlatform,
    LocaleFormats, format_printf_locale, localized_label_text, parse_key_stroke,
};

pub const SWING_PACKAGE: &str = "com.eteks.sweethome3d.swing";
pub const HOME_PANE: &str = "com.eteks.sweethome3d.swing.HomePane";
pub const COMPASS_PANEL: &str = "com.eteks.sweethome3d.swing.CompassPanel";
pub const WALL_PANEL: &str = "com.eteks.sweethome3d.swing.WallPanel";
pub const BASEBOARD_CHOICE: &str = "com.eteks.sweethome3d.swing.BaseboardChoiceComponent";
pub const ROOM_PANEL: &str = "com.eteks.sweethome3d.swing.RoomPanel";
pub const POLYLINE_PANEL: &str = "com.eteks.sweethome3d.swing.PolylinePanel";
pub const DIMENSION_LINE_PANEL: &str = "com.eteks.sweethome3d.swing.DimensionLinePanel";
pub const LABEL_PANEL: &str = "com.eteks.sweethome3d.swing.LabelPanel";
pub const FONT_NAME_COMBO_BOX: &str = "com.eteks.sweethome3d.swing.FontNameComboBox";
pub const HOME_3D_ATTRIBUTES_PANEL: &str = "com.eteks.sweethome3d.swing.Home3DAttributesPanel";
pub const HOME_FURNITURE_PANEL: &str = "com.eteks.sweethome3d.swing.HomeFurniturePanel";
pub const MODEL_MATERIALS_COMPONENT: &str = "com.eteks.sweethome3d.swing.ModelMaterialsComponent";
pub const LEVEL_PANEL: &str = "com.eteks.sweethome3d.swing.LevelPanel";
pub const FURNITURE_TABLE: &str = "com.eteks.sweethome3d.swing.FurnitureTable";
pub const OBSERVER_CAMERA_PANEL: &str = "com.eteks.sweethome3d.swing.ObserverCameraPanel";
pub const BACKGROUND_IMAGE_PANEL: &str =
    "com.eteks.sweethome3d.swing.BackgroundImageWizardStepsPanel";
pub const WIZARD_PANE: &str = "com.eteks.sweethome3d.swing.WizardPane";
pub const TEXTURE_CHOICE: &str = "com.eteks.sweethome3d.swing.TextureChoiceComponent";
pub const ADDITIONAL_PROPERTIES_PANEL: &str =
    "com.eteks.sweethome3d.swing.AdditionalPropertiesPanel";
pub const BACKGROUND_IMAGE_CONTROLLER: &str =
    "com.eteks.sweethome3d.viewcontroller.BackgroundImageWizardController";
pub const PLAN_CONTROLLER: &str = "com.eteks.sweethome3d.viewcontroller.PlanController";
pub const HOME_FURNITURE_CONTROLLER: &str =
    "com.eteks.sweethome3d.viewcontroller.HomeFurnitureController";
pub const ROOM_CONTROLLER: &str = "com.eteks.sweethome3d.viewcontroller.RoomController";
pub const WALL_CONTROLLER: &str = "com.eteks.sweethome3d.viewcontroller.WallController";
pub const BASEBOARD_CHOICE_CONTROLLER: &str =
    "com.eteks.sweethome3d.viewcontroller.BaseboardChoiceController";

const JDK_BASIC: &str = "com.sun.swing.internal.plaf.basic.resources.basic";
const LENGTH_UNIT: &str = "com.eteks.sweethome3d.model.LengthUnit";

#[derive(Debug, Clone, Copy)]
struct ResourceSpec {
    class: &'static str,
    key: &'static str,
    unit: bool,
}

macro_rules! resources {
    ($(($class:expr, $key:literal $(, $unit:ident)?)),* $(,)?) => {
        &[
            $(ResourceSpec {
                class: $class,
                key: $key,
                unit: resources!(@unit $($unit)?),
            }),*
        ]
    };
    (@unit unit) => { true };
    (@unit) => { false };
}

const TEXT_RESOURCES: &[ResourceSpec] = resources![
    (PLAN_CONTROLLER, "levelName"),
    (FONT_NAME_COMBO_BOX, "systemFontName"),
    (FONT_NAME_COMBO_BOX, "unavailableFontName"),
    (COMPASS_PANEL, "compass.title"),
    (COMPASS_PANEL, "compassRosePanel.title"),
    (COMPASS_PANEL, "xLabel.text", unit),
    (COMPASS_PANEL, "yLabel.text", unit),
    (COMPASS_PANEL, "diameterLabel.text", unit),
    (COMPASS_PANEL, "visibleCheckBox.text"),
    (COMPASS_PANEL, "geographicLocationPanel.title"),
    (COMPASS_PANEL, "latitudeLabel.text"),
    (COMPASS_PANEL, "longitudeLabel.text"),
    (COMPASS_PANEL, "timeZoneLabel.text"),
    (COMPASS_PANEL, "northDirectionLabel.text"),
    (WALL_PANEL, "wall.title"),
    (WALL_PANEL, "startPointPanel.title"),
    (WALL_PANEL, "endPointPanel.title"),
    (WALL_PANEL, "xLabel.text", unit),
    (WALL_PANEL, "yLabel.text", unit),
    (WALL_PANEL, "distanceToEndPointLabel.text", unit),
    (WALL_PANEL, "leftSidePanel.title"),
    (WALL_PANEL, "leftSideColorRadioButton.text"),
    (WALL_PANEL, "leftSideTextureRadioButton.text"),
    (WALL_PANEL, "leftSideMattRadioButton.text"),
    (WALL_PANEL, "leftSideShinyRadioButton.text"),
    (WALL_PANEL, "rightSidePanel.title"),
    (WALL_PANEL, "rightSideColorRadioButton.text"),
    (WALL_PANEL, "rightSideTextureRadioButton.text"),
    (WALL_PANEL, "rightSideMattRadioButton.text"),
    (WALL_PANEL, "rightSideShinyRadioButton.text"),
    (WALL_PANEL, "topPanel.title"),
    (WALL_PANEL, "patternLabel.text"),
    (WALL_PANEL, "topColorLabel.text"),
    (WALL_PANEL, "topDefaultColorRadioButton.text"),
    (WALL_PANEL, "topColorRadioButton.text"),
    (WALL_PANEL, "topColorDialog.title"),
    (WALL_PANEL, "heightPanel.title"),
    (WALL_PANEL, "rectangularWallRadioButton.text"),
    (WALL_PANEL, "rectangularWallHeightLabel.text", unit),
    (WALL_PANEL, "slopingWallRadioButton.text"),
    (WALL_PANEL, "slopingWallHeightAtStartLabel.text"),
    (WALL_PANEL, "slopingWallHeightAtEndLabel.text"),
    (WALL_PANEL, "thicknessLabel.text", unit),
    (WALL_PANEL, "arcExtentLabel.text"),
    (WALL_PANEL, "arcExtentSpinner.tooltip"),
    (WALL_PANEL, "MODIFY_LEFT_SIDE_BASEBOARD.Name"),
    (WALL_PANEL, "MODIFY_RIGHT_SIDE_BASEBOARD.Name"),
    (WALL_PANEL, "leftSideColorDialog.title"),
    (WALL_PANEL, "rightSideColorDialog.title"),
    (WALL_PANEL, "leftSideBaseboardDialog.title"),
    (WALL_PANEL, "rightSideBaseboardDialog.title"),
    (WALL_CONTROLLER, "leftSideTextureTitle"),
    (WALL_CONTROLLER, "rightSideTextureTitle"),
    (BASEBOARD_CHOICE, "visibleCheckBox.text"),
    (BASEBOARD_CHOICE, "sameColorAsWallRadioButton.text"),
    (BASEBOARD_CHOICE, "colorRadioButton.text"),
    (BASEBOARD_CHOICE, "textureRadioButton.text"),
    (BASEBOARD_CHOICE, "heightLabel.text", unit),
    (BASEBOARD_CHOICE, "thicknessLabel.text", unit),
    (ROOM_PANEL, "room.title"),
    (ROOM_PANEL, "nameAndAreaPanel.title"),
    (ROOM_PANEL, "nameLabel.text"),
    (ROOM_PANEL, "areaVisibleCheckBox.text"),
    (ROOM_PANEL, "floorVisibleCheckBox.text"),
    (ROOM_PANEL, "floorPanel.title"),
    (ROOM_PANEL, "floorColorRadioButton.text"),
    (ROOM_PANEL, "floorTextureRadioButton.text"),
    (ROOM_PANEL, "floorMattRadioButton.text"),
    (ROOM_PANEL, "floorShinyRadioButton.text"),
    (ROOM_PANEL, "ceilingVisibleCheckBox.text"),
    (ROOM_PANEL, "ceilingPanel.title"),
    (ROOM_PANEL, "ceilingColorRadioButton.text"),
    (ROOM_PANEL, "ceilingTextureRadioButton.text"),
    (ROOM_PANEL, "ceilingMattRadioButton.text"),
    (ROOM_PANEL, "ceilingShinyRadioButton.text"),
    (ROOM_PANEL, "ceilingFlatCheckBox.text"),
    (ROOM_PANEL, "splitSurroundingWallsCheckBox.tooltip"),
    (ROOM_PANEL, "splitSurroundingWallsCheckBox.text"),
    (ROOM_PANEL, "wallSidesPanel.title"),
    (ROOM_PANEL, "wallSidesColorRadioButton.text"),
    (ROOM_PANEL, "wallSidesTextureRadioButton.text"),
    (ROOM_PANEL, "wallSidesMattRadioButton.text"),
    (ROOM_PANEL, "wallSidesShinyRadioButton.text"),
    (ROOM_PANEL, "wallSidesBaseboardPanel.title"),
    (ROOM_PANEL, "floorColorDialog.title"),
    (ROOM_PANEL, "ceilingColorDialog.title"),
    (ROOM_PANEL, "wallSidesColorDialog.title"),
    (BASEBOARD_CHOICE, "colorDialog.title"),
    (ROOM_CONTROLLER, "floorTextureTitle"),
    (ROOM_CONTROLLER, "ceilingTextureTitle"),
    (ROOM_CONTROLLER, "wallSidesTextureTitle"),
    (BASEBOARD_CHOICE_CONTROLLER, "baseboardTextureTitle"),
    (POLYLINE_PANEL, "polyline.title"),
    (POLYLINE_PANEL, "thicknessLabel.text", unit),
    (POLYLINE_PANEL, "arrowsStyleLabel.text"),
    (POLYLINE_PANEL, "joinStyleLabel.text"),
    (POLYLINE_PANEL, "dashStyleLabel.text"),
    (POLYLINE_PANEL, "dashOffsetLabel.text"),
    (POLYLINE_PANEL, "colorLabel.text"),
    (POLYLINE_PANEL, "visibleIn3DViewCheckBox.text"),
    (DIMENSION_LINE_PANEL, "dimensionLineModification.title"),
    (DIMENSION_LINE_PANEL, "dimensionLineCreation.title"),
    (DIMENSION_LINE_PANEL, "startPointPanel.title"),
    (DIMENSION_LINE_PANEL, "endPointPanel.title"),
    (DIMENSION_LINE_PANEL, "xLabel.text", unit),
    (DIMENSION_LINE_PANEL, "yLabel.text", unit),
    (DIMENSION_LINE_PANEL, "elevationLabel.text", unit),
    (DIMENSION_LINE_PANEL, "distanceToEndPointLabel.text", unit),
    (DIMENSION_LINE_PANEL, "offsetLabel.text", unit),
    (DIMENSION_LINE_PANEL, "planDimensionLineRadioButton.text"),
    (
        DIMENSION_LINE_PANEL,
        "elevationDimensionLineRadioButton.text"
    ),
    (DIMENSION_LINE_PANEL, "stylePanel.title"),
    (DIMENSION_LINE_PANEL, "lengthFontSizeLabel.text", unit),
    (DIMENSION_LINE_PANEL, "colorLabel.text"),
    (DIMENSION_LINE_PANEL, "colorDialog.title"),
    (DIMENSION_LINE_PANEL, "rendering3DPanel.title"),
    (DIMENSION_LINE_PANEL, "visibleIn3DViewCheckBox.text"),
    (DIMENSION_LINE_PANEL, "pitchLabel.text"),
    (DIMENSION_LINE_PANEL, "pitch0DegreeRadioButton.text"),
    (DIMENSION_LINE_PANEL, "pitch90DegreeRadioButton.text"),
    (LABEL_PANEL, "labelModification.title"),
    (LABEL_PANEL, "labelCreation.title"),
    (LABEL_PANEL, "textAndStylePanel.title"),
    (LABEL_PANEL, "textLabel.text"),
    (LABEL_PANEL, "alignmentLabel.text"),
    (LABEL_PANEL, "leftAlignmentRadioButton.text"),
    (LABEL_PANEL, "centerAlignmentRadioButton.text"),
    (LABEL_PANEL, "rightAlignmentRadioButton.text"),
    (LABEL_PANEL, "fontNameLabel.text"),
    (LABEL_PANEL, "fontSizeLabel.text", unit),
    (LABEL_PANEL, "colorLabel.text"),
    (LABEL_PANEL, "rendering3DPanel.title"),
    (LABEL_PANEL, "visibleIn3DViewCheckBox.text"),
    (LABEL_PANEL, "pitchLabel.text"),
    (LABEL_PANEL, "pitch0DegreeRadioButton.text"),
    (LABEL_PANEL, "pitch90DegreeRadioButton.text"),
    (LABEL_PANEL, "elevationLabel.text", unit),
    (HOME_3D_ATTRIBUTES_PANEL, "home3DAttributes.title"),
    (HOME_3D_ATTRIBUTES_PANEL, "groundPanel.title"),
    (HOME_3D_ATTRIBUTES_PANEL, "groundColorRadioButton.text"),
    (HOME_3D_ATTRIBUTES_PANEL, "groundTextureRadioButton.text"),
    (
        HOME_3D_ATTRIBUTES_PANEL,
        "backgroundImageVisibleOnGround3DCheckBox.text"
    ),
    (HOME_3D_ATTRIBUTES_PANEL, "skyPanel.title"),
    (HOME_3D_ATTRIBUTES_PANEL, "skyColorRadioButton.text"),
    (HOME_3D_ATTRIBUTES_PANEL, "skyTextureRadioButton.text"),
    (HOME_3D_ATTRIBUTES_PANEL, "renderingPanel.title"),
    (HOME_3D_ATTRIBUTES_PANEL, "brightnessLabel.text"),
    (HOME_3D_ATTRIBUTES_PANEL, "darkLabel.text"),
    (HOME_3D_ATTRIBUTES_PANEL, "brightLabel.text"),
    (HOME_3D_ATTRIBUTES_PANEL, "wallsTransparencyLabel.text"),
    (HOME_3D_ATTRIBUTES_PANEL, "opaqueLabel.text"),
    (HOME_3D_ATTRIBUTES_PANEL, "invisibleLabel.text"),
    (HOME_FURNITURE_PANEL, "homeFurniture.title"),
    (HOME_FURNITURE_PANEL, "namePanel.title"),
    (HOME_FURNITURE_PANEL, "nameAndPricePanel.title"),
    (HOME_FURNITURE_PANEL, "nameLabel.text"),
    (HOME_FURNITURE_PANEL, "nameVisibleCheckBox.text"),
    (HOME_FURNITURE_PANEL, "descriptionLabel.text"),
    (HOME_FURNITURE_PANEL, "priceLabel.text"),
    (HOME_FURNITURE_PANEL, "valueAddedTaxPercentageLabel.text"),
    (HOME_FURNITURE_PANEL, "locationPanel.title"),
    (HOME_FURNITURE_PANEL, "xLabel.text", unit),
    (HOME_FURNITURE_PANEL, "yLabel.text", unit),
    (HOME_FURNITURE_PANEL, "elevationLabel.text", unit),
    (HOME_FURNITURE_PANEL, "angleLabel.text"),
    (HOME_FURNITURE_PANEL, "basePlanItemCheckBox.text"),
    (HOME_FURNITURE_PANEL, "orientationPanel.title"),
    (HOME_FURNITURE_PANEL, "verticalRotationLabel.text"),
    (HOME_FURNITURE_PANEL, "horizontalRotationLabel.text"),
    (HOME_FURNITURE_PANEL, "pitchRadioButton.text"),
    (HOME_FURNITURE_PANEL, "rollRadioButton.text"),
    (HOME_FURNITURE_PANEL, "sizePanel.title"),
    (HOME_FURNITURE_PANEL, "widthLabel.text", unit),
    (HOME_FURNITURE_PANEL, "depthLabel.text", unit),
    (HOME_FURNITURE_PANEL, "heightLabel.text", unit),
    (HOME_FURNITURE_PANEL, "keepProportionsCheckBox.text"),
    (HOME_FURNITURE_PANEL, "modelTransformationsButton.text"),
    (HOME_FURNITURE_PANEL, "mannequinTransformationsButton.text"),
    (HOME_FURNITURE_PANEL, "mirroredModelCheckBox.text"),
    (HOME_FURNITURE_PANEL, "colorAndTexturePanel.title"),
    (
        HOME_FURNITURE_PANEL,
        "defaultColorAndTextureRadioButton.text"
    ),
    (HOME_FURNITURE_PANEL, "colorRadioButton.text"),
    (HOME_FURNITURE_PANEL, "textureRadioButton.text"),
    (HOME_FURNITURE_PANEL, "modelMaterialsRadioButton.text"),
    (HOME_FURNITURE_PANEL, "shininessPanel.title"),
    (HOME_FURNITURE_PANEL, "defaultShininessRadioButton.text"),
    (HOME_FURNITURE_PANEL, "mattRadioButton.text"),
    (HOME_FURNITURE_PANEL, "shinyRadioButton.text"),
    (HOME_FURNITURE_PANEL, "visibleCheckBox.text"),
    (HOME_FURNITURE_PANEL, "lightPowerLabel.text"),
    (HOME_FURNITURE_PANEL, "colorDialog.title"),
    (HOME_FURNITURE_CONTROLLER, "textureTitle"),
    (HOME_FURNITURE_CONTROLLER, "modelMaterialsTitle"),
    (FURNITURE_TABLE, "levelColumn"),
    (MODEL_MATERIALS_COMPONENT, "modifyButton.text"),
    (MODEL_MATERIALS_COMPONENT, "previewLabel.text"),
    (MODEL_MATERIALS_COMPONENT, "materialsLabel.text"),
    (MODEL_MATERIALS_COMPONENT, "colorAndTextureLabel.text"),
    (
        MODEL_MATERIALS_COMPONENT,
        "defaultColorAndTextureRadioButton.text"
    ),
    (MODEL_MATERIALS_COMPONENT, "invisibleRadioButton.text"),
    (MODEL_MATERIALS_COMPONENT, "colorRadioButton.text"),
    (MODEL_MATERIALS_COMPONENT, "colorDialog.title"),
    (MODEL_MATERIALS_COMPONENT, "textureRadioButton.text"),
    (MODEL_MATERIALS_COMPONENT, "shininessLabel.text"),
    (MODEL_MATERIALS_COMPONENT, "mattLabel.text"),
    (MODEL_MATERIALS_COMPONENT, "shinyLabel.text"),
    (TEXTURE_CHOICE, "searchLabel.text"),
    (TEXTURE_CHOICE, "chosenTextureLabel.text"),
    (TEXTURE_CHOICE, "xOffsetLabel.text"),
    (TEXTURE_CHOICE, "yOffsetLabel.text"),
    (TEXTURE_CHOICE, "angleLabel.text"),
    (TEXTURE_CHOICE, "scaleLabel.text"),
    (TEXTURE_CHOICE, "importTextureButton.text"),
    (TEXTURE_CHOICE, "modifyTextureButton.text"),
    (TEXTURE_CHOICE, "deleteTextureButton.text"),
    (LEVEL_PANEL, "level.title"),
    (LEVEL_PANEL, "viewableCheckBox.text"),
    (LEVEL_PANEL, "nameLabel.text"),
    (LEVEL_PANEL, "elevationLabel.text", unit),
    (LEVEL_PANEL, "floorThicknessLabel.text", unit),
    (LEVEL_PANEL, "heightLabel.text", unit),
    (LEVEL_PANEL, "levelsSummaryLabel.text"),
    (LEVEL_PANEL, "nameColumn"),
    (LEVEL_PANEL, "elevationColumn"),
    (LEVEL_PANEL, "floorThicknessColumn"),
    (LEVEL_PANEL, "heightColumn"),
    (LEVEL_PANEL, "INCREASE_ELEVATION_INDEX.ShortDescription"),
    (LEVEL_PANEL, "DECREASE_ELEVATION_INDEX.ShortDescription"),
    (OBSERVER_CAMERA_PANEL, "observerCamera.title"),
    (OBSERVER_CAMERA_PANEL, "locationPanel.title"),
    (OBSERVER_CAMERA_PANEL, "xLabel.text", unit),
    (OBSERVER_CAMERA_PANEL, "yLabel.text", unit),
    (OBSERVER_CAMERA_PANEL, "elevationLabel.text", unit),
    (OBSERVER_CAMERA_PANEL, "anglesPanel.title"),
    (OBSERVER_CAMERA_PANEL, "yawLabel.text"),
    (OBSERVER_CAMERA_PANEL, "pitchLabel.text"),
    (OBSERVER_CAMERA_PANEL, "fieldOfViewLabel.text"),
    (
        OBSERVER_CAMERA_PANEL,
        "adjustObserverCameraElevationCheckBox.text"
    ),
    (BACKGROUND_IMAGE_PANEL, "imageChoiceLabel.text"),
    (BACKGROUND_IMAGE_PANEL, "imageChangeLabel.text"),
    (BACKGROUND_IMAGE_PANEL, "imageChoiceButton.text"),
    (BACKGROUND_IMAGE_PANEL, "imageChangeButton.text"),
    (BACKGROUND_IMAGE_PANEL, "imageChoiceErrorLabel.text"),
    (BACKGROUND_IMAGE_PANEL, "imageChoiceDialog.title"),
    (BACKGROUND_IMAGE_PANEL, "imageChoiceError"),
    (BACKGROUND_IMAGE_PANEL, "imageChoiceFormatError"),
    (BACKGROUND_IMAGE_PANEL, "reduceImageSize.title"),
    (BACKGROUND_IMAGE_PANEL, "reduceImageSize.message"),
    (BACKGROUND_IMAGE_PANEL, "reduceImageSize.reduceSize"),
    (BACKGROUND_IMAGE_PANEL, "reduceImageSize.keepUnchanged"),
    (BACKGROUND_IMAGE_PANEL, "reduceImageSize.cancel"),
    (BACKGROUND_IMAGE_PANEL, "scaleLabel.text"),
    (BACKGROUND_IMAGE_PANEL, "scaleDistanceLabel.text", unit),
    (BACKGROUND_IMAGE_PANEL, "originLabel.text"),
    (BACKGROUND_IMAGE_PANEL, "xOriginLabel.text", unit),
    (BACKGROUND_IMAGE_PANEL, "yOriginLabel.text", unit),
    (BACKGROUND_IMAGE_CONTROLLER, "wizard.title"),
    (PLAN_CONTROLLER, "rotationToolTipFeedback"),
    (PLAN_CONTROLLER, "pitchRotationToolTipFeedback"),
    (PLAN_CONTROLLER, "rollRotationToolTipFeedback"),
    (PLAN_CONTROLLER, "elevationToolTipFeedback"),
    (PLAN_CONTROLLER, "heightResizeToolTipFeedback"),
    (PLAN_CONTROLLER, "widthResizeToolTipFeedback"),
    (PLAN_CONTROLLER, "depthResizeToolTipFeedback"),
    (PLAN_CONTROLLER, "wallLengthToolTipFeedback"),
    (PLAN_CONTROLLER, "wallAngleToolTipFeedback"),
    (PLAN_CONTROLLER, "wallThicknessToolTipFeedback"),
    (PLAN_CONTROLLER, "roomSideLengthToolTipFeedback"),
    (PLAN_CONTROLLER, "roomDiagonalLengthToolTipFeedback"),
    (PLAN_CONTROLLER, "roomSideAngleToolTipFeedback"),
    (PLAN_CONTROLLER, "polylineSegmentLengthToolTipFeedback"),
    (PLAN_CONTROLLER, "polylineSegmentAngleToolTipFeedback"),
    (PLAN_CONTROLLER, "diameterToolTipFeedback"),
    (PLAN_CONTROLLER, "wallArcRadiusToolTipFeedback"),
    (PLAN_CONTROLLER, "wallArcExtentToolTipFeedback"),
    (WIZARD_PANE, "backOptionButton.text"),
    (WIZARD_PANE, "nextOptionButton.text"),
    (WIZARD_PANE, "finishOptionButton.text"),
    (WIZARD_PANE, "cancelOption"),
    (TEXTURE_CHOICE, "availableTexturesLabel.text"),
    (ADDITIONAL_PROPERTIES_PANEL, "modifyContentButton.text"),
    (HOME_PANE, "error.title"),
    (HOME_PANE, "SELECT_OBJECT_MENU.Name"),
    (HOME_PANE, "TOGGLE_SELECTION_MENU.Name"),
    (HOME_PANE, "ALIGN_OR_DISTRIBUTE_MENU.Name"),
    (HOME_PANE, "MODIFY_TEXT_STYLE.Name"),
    (HOME_PANE, "selectObject.compass"),
    (HOME_PANE, "selectObject.furniture"),
    (HOME_PANE, "selectObject.wall"),
    (HOME_PANE, "selectObject.floor"),
    (HOME_PANE, "selectObject.ceiling"),
    (HOME_PANE, "selectObject.room"),
    (HOME_PANE, "selectObject.polyline"),
    (HOME_PANE, "selectObject.dimensionLine"),
    (HOME_PANE, "selectObject.label"),
    (HOME_PANE, "NoStoredPointOfView"),
    (HOME_PANE, "showStoreCameraDialog.message"),
    (HOME_PANE, "showStoreCameraDialog.title"),
    (HOME_PANE, "showDeletedCamerasDialog.message"),
    (HOME_PANE, "showDeletedCamerasDialog.title"),
    (HOME_PANE, "confirmDeleteCameras.message"),
    (HOME_PANE, "confirmDeleteCameras.delete"),
    (HOME_PANE, "confirmDeleteCameras.cancel"),
];

const MNEMONIC_RESOURCES: &[(&str, &str)] = &[
    (COMPASS_PANEL, "xLabel.mnemonic"),
    (COMPASS_PANEL, "yLabel.mnemonic"),
    (COMPASS_PANEL, "diameterLabel.mnemonic"),
    (COMPASS_PANEL, "visibleCheckBox.mnemonic"),
    (COMPASS_PANEL, "latitudeLabel.mnemonic"),
    (COMPASS_PANEL, "longitudeLabel.mnemonic"),
    (COMPASS_PANEL, "timeZoneLabel.mnemonic"),
    (COMPASS_PANEL, "northDirectionLabel.mnemonic"),
    (WALL_PANEL, "xLabel.mnemonic"),
    (WALL_PANEL, "yLabel.mnemonic"),
    (WALL_PANEL, "leftSideColorRadioButton.mnemonic"),
    (WALL_PANEL, "leftSideTextureRadioButton.mnemonic"),
    (WALL_PANEL, "leftSideMattRadioButton.mnemonic"),
    (WALL_PANEL, "leftSideShinyRadioButton.mnemonic"),
    (WALL_PANEL, "rightSideColorRadioButton.mnemonic"),
    (WALL_PANEL, "rightSideTextureRadioButton.mnemonic"),
    (WALL_PANEL, "rightSideMattRadioButton.mnemonic"),
    (WALL_PANEL, "rightSideShinyRadioButton.mnemonic"),
    (WALL_PANEL, "patternLabel.mnemonic"),
    (WALL_PANEL, "topDefaultColorRadioButton.mnemonic"),
    (WALL_PANEL, "topColorRadioButton.mnemonic"),
    (WALL_PANEL, "rectangularWallHeightLabel.mnemonic"),
    (WALL_PANEL, "thicknessLabel.mnemonic"),
    (WALL_PANEL, "arcExtentLabel.mnemonic"),
    (BASEBOARD_CHOICE, "visibleCheckBox.mnemonic"),
    (BASEBOARD_CHOICE, "sameColorAsWallRadioButton.mnemonic"),
    (BASEBOARD_CHOICE, "colorRadioButton.mnemonic"),
    (BASEBOARD_CHOICE, "textureRadioButton.mnemonic"),
    (BASEBOARD_CHOICE, "heightLabel.mnemonic"),
    (BASEBOARD_CHOICE, "thicknessLabel.mnemonic"),
    (ROOM_PANEL, "nameLabel.mnemonic"),
    (ROOM_PANEL, "areaVisibleCheckBox.mnemonic"),
    (ROOM_PANEL, "floorVisibleCheckBox.mnemonic"),
    (ROOM_PANEL, "floorColorRadioButton.mnemonic"),
    (ROOM_PANEL, "floorTextureRadioButton.mnemonic"),
    (ROOM_PANEL, "floorMattRadioButton.mnemonic"),
    (ROOM_PANEL, "floorShinyRadioButton.mnemonic"),
    (ROOM_PANEL, "ceilingVisibleCheckBox.mnemonic"),
    (ROOM_PANEL, "ceilingColorRadioButton.mnemonic"),
    (ROOM_PANEL, "ceilingTextureRadioButton.mnemonic"),
    (ROOM_PANEL, "ceilingMattRadioButton.mnemonic"),
    (ROOM_PANEL, "ceilingShinyRadioButton.mnemonic"),
    (ROOM_PANEL, "ceilingFlatCheckBox.mnemonic"),
    (POLYLINE_PANEL, "thicknessLabel.mnemonic"),
    (POLYLINE_PANEL, "arrowsStyleLabel.mnemonic"),
    (POLYLINE_PANEL, "joinStyleLabel.mnemonic"),
    (POLYLINE_PANEL, "dashStyleLabel.mnemonic"),
    (POLYLINE_PANEL, "dashOffsetLabel.mnemonic"),
    (POLYLINE_PANEL, "colorLabel.mnemonic"),
    (POLYLINE_PANEL, "visibleIn3DViewCheckBox.mnemonic"),
    (DIMENSION_LINE_PANEL, "xLabel.mnemonic"),
    (DIMENSION_LINE_PANEL, "yLabel.mnemonic"),
    (DIMENSION_LINE_PANEL, "elevationLabel.mnemonic"),
    (DIMENSION_LINE_PANEL, "distanceToEndPointLabel.mnemonic"),
    (DIMENSION_LINE_PANEL, "offsetLabel.mnemonic"),
    (
        DIMENSION_LINE_PANEL,
        "planDimensionLineRadioButton.mnemonic",
    ),
    (
        DIMENSION_LINE_PANEL,
        "elevationDimensionLineRadioButton.mnemonic",
    ),
    (DIMENSION_LINE_PANEL, "lengthFontSizeLabel.mnemonic"),
    (DIMENSION_LINE_PANEL, "visibleIn3DViewCheckBox.mnemonic"),
    (DIMENSION_LINE_PANEL, "pitch0DegreeRadioButton.mnemonic"),
    (DIMENSION_LINE_PANEL, "pitch90DegreeRadioButton.mnemonic"),
    (LABEL_PANEL, "textLabel.mnemonic"),
    (LABEL_PANEL, "fontNameLabel.mnemonic"),
    (LABEL_PANEL, "leftAlignmentRadioButton.mnemonic"),
    (LABEL_PANEL, "centerAlignmentRadioButton.mnemonic"),
    (LABEL_PANEL, "rightAlignmentRadioButton.mnemonic"),
    (LABEL_PANEL, "fontSizeLabel.mnemonic"),
    (LABEL_PANEL, "visibleIn3DViewCheckBox.mnemonic"),
    (LABEL_PANEL, "pitch0DegreeRadioButton.mnemonic"),
    (LABEL_PANEL, "pitch90DegreeRadioButton.mnemonic"),
    (LABEL_PANEL, "elevationLabel.mnemonic"),
    (HOME_3D_ATTRIBUTES_PANEL, "groundColorRadioButton.mnemonic"),
    (
        HOME_3D_ATTRIBUTES_PANEL,
        "groundTextureRadioButton.mnemonic",
    ),
    (
        HOME_3D_ATTRIBUTES_PANEL,
        "backgroundImageVisibleOnGround3DCheckBox.mnemonic",
    ),
    (HOME_3D_ATTRIBUTES_PANEL, "skyColorRadioButton.mnemonic"),
    (HOME_3D_ATTRIBUTES_PANEL, "skyTextureRadioButton.mnemonic"),
    (HOME_3D_ATTRIBUTES_PANEL, "brightnessLabel.mnemonic"),
    (HOME_3D_ATTRIBUTES_PANEL, "wallsTransparencyLabel.mnemonic"),
    (LEVEL_PANEL, "viewableCheckBox.mnemonic"),
    (LEVEL_PANEL, "nameLabel.mnemonic"),
    (LEVEL_PANEL, "elevationLabel.mnemonic"),
    (LEVEL_PANEL, "floorThicknessLabel.mnemonic"),
    (LEVEL_PANEL, "heightLabel.mnemonic"),
    (OBSERVER_CAMERA_PANEL, "xLabel.mnemonic"),
    (OBSERVER_CAMERA_PANEL, "yLabel.mnemonic"),
    (OBSERVER_CAMERA_PANEL, "elevationLabel.mnemonic"),
    (OBSERVER_CAMERA_PANEL, "yawLabel.mnemonic"),
    (OBSERVER_CAMERA_PANEL, "pitchLabel.mnemonic"),
    (OBSERVER_CAMERA_PANEL, "fieldOfViewLabel.mnemonic"),
    (
        OBSERVER_CAMERA_PANEL,
        "adjustObserverCameraElevationCheckBox.mnemonic",
    ),
    (BACKGROUND_IMAGE_PANEL, "imageChoiceButton.mnemonic"),
    (BACKGROUND_IMAGE_PANEL, "imageChangeButton.mnemonic"),
    (BACKGROUND_IMAGE_PANEL, "scaleDistanceLabel.mnemonic"),
    (BACKGROUND_IMAGE_PANEL, "xOriginLabel.mnemonic"),
    (BACKGROUND_IMAGE_PANEL, "yOriginLabel.mnemonic"),
    (WIZARD_PANE, "backOptionButton.mnemonic"),
    (WIZARD_PANE, "nextOptionButton.mnemonic"),
    (WIZARD_PANE, "finishOptionButton.mnemonic"),
];

pub const PLAN_DIALOG_ACTIONS: &[&str] = &[
    "UNDO",
    "REDO",
    "CUT",
    "COPY",
    "PASTE",
    "PASTE_STYLE",
    "DELETE",
    "MODIFY_FURNITURE",
    "GROUP_FURNITURE",
    "UNGROUP_FURNITURE",
    "ALIGN_FURNITURE_ON_TOP",
    "ALIGN_FURNITURE_ON_BOTTOM",
    "ALIGN_FURNITURE_ON_LEFT",
    "ALIGN_FURNITURE_ON_RIGHT",
    "ALIGN_FURNITURE_ON_FRONT_SIDE",
    "ALIGN_FURNITURE_ON_BACK_SIDE",
    "ALIGN_FURNITURE_ON_LEFT_SIDE",
    "ALIGN_FURNITURE_ON_RIGHT_SIDE",
    "ALIGN_FURNITURE_SIDE_BY_SIDE",
    "DISTRIBUTE_FURNITURE_HORIZONTALLY",
    "DISTRIBUTE_FURNITURE_VERTICALLY",
    "RESET_FURNITURE_ELEVATION",
    "EXPORT_TO_SVG",
    "SELECT",
    "PAN",
    "CREATE_WALLS",
    "CREATE_ROOMS",
    "CREATE_DIMENSION_LINES",
    "CREATE_POLYLINES",
    "CREATE_LABELS",
    "DELETE_SELECTION",
    "LOCK_BASE_PLAN",
    "UNLOCK_BASE_PLAN",
    "ENABLE_MAGNETISM",
    "DISABLE_MAGNETISM",
    "FLIP_HORIZONTALLY",
    "FLIP_VERTICALLY",
    "MODIFY_COMPASS",
    "MODIFY_WALL",
    "JOIN_WALLS",
    "REVERSE_WALL_DIRECTION",
    "SPLIT_WALL",
    "MODIFY_ROOM",
    "RECOMPUTE_ROOM_POINTS",
    "ADD_ROOM_POINT",
    "DELETE_ROOM_POINT",
    "MODIFY_POLYLINE",
    "MODIFY_DIMENSION_LINE",
    "MODIFY_LABEL",
    "INCREASE_TEXT_SIZE",
    "DECREASE_TEXT_SIZE",
    "TOGGLE_BOLD_STYLE",
    "TOGGLE_ITALIC_STYLE",
    "IMPORT_BACKGROUND_IMAGE",
    "MODIFY_BACKGROUND_IMAGE",
    "HIDE_BACKGROUND_IMAGE",
    "SHOW_BACKGROUND_IMAGE",
    "DELETE_BACKGROUND_IMAGE",
    "ADD_LEVEL",
    "ADD_LEVEL_AT_SAME_ELEVATION",
    "MAKE_LEVEL_VIEWABLE",
    "MAKE_LEVEL_UNVIEWABLE",
    "MAKE_LEVEL_ONLY_VIEWABLE_ONE",
    "MAKE_ALL_LEVELS_VIEWABLE",
    "MODIFY_LEVEL",
    "DELETE_LEVEL",
    "ZOOM_OUT",
    "ZOOM_IN",
    "SELECT_OBJECT",
    "TOGGLE_SELECTION",
    "VIEW_FROM_TOP",
    "VIEW_FROM_OBSERVER",
    "MODIFY_OBSERVER",
    "STORE_POINT_OF_VIEW",
    "DELETE_POINTS_OF_VIEW",
    "CREATE_PHOTOS_AT_POINTS_OF_VIEW",
    "DETACH_3D_VIEW",
    "ATTACH_3D_VIEW",
    "DISPLAY_ALL_LEVELS",
    "DISPLAY_SELECTED_LEVEL",
    "MODIFY_3D_ATTRIBUTES",
    "SELECT_ALL",
    "SELECT_ALL_AT_ALL_LEVELS",
];

#[derive(Debug, Clone)]
pub struct PlanDialogLocalization {
    language: String,
    values: BTreeMap<String, String>,
    mnemonics: BTreeMap<String, KeyStroke>,
    actions: BTreeMap<String, ActionStrings>,
    formats: LocaleFormats,
    unit: PreferenceLengthUnit,
    unit_name: String,
    square_meter_unit: String,
    square_foot_unit: String,
    wall_orientation_start: String,
    wall_orientation_end: String,
    wall_orientation_description: String,
    pub ok: String,
    pub cancel: String,
    pub apply: String,
}

impl PlanDialogLocalization {
    pub fn load(
        source_root: &Path,
        language: &str,
        unit: PreferenceLengthUnit,
        os_name: &str,
        platform: LabelPlatform,
    ) -> Result<Self, I18nError> {
        let catalog =
            I18nCatalog::from_directory(source_root, language, Some("US"), I18nLimits::default())?;
        let unit_key = match unit {
            PreferenceLengthUnit::Millimeter => "millimeterUnit",
            PreferenceLengthUnit::Centimeter => "centimeterUnit",
            PreferenceLengthUnit::Meter => "meterUnit",
            PreferenceLengthUnit::Inch
            | PreferenceLengthUnit::InchFraction
            | PreferenceLengthUnit::InchDecimals => "inchUnit",
            PreferenceLengthUnit::FootDecimals => "footUnit",
        };
        let unit_name = catalog.lookup_class(LENGTH_UNIT, unit_key)?;
        let mut values = BTreeMap::new();
        for spec in TEXT_RESOURCES {
            let value = if spec.unit {
                catalog.format_class(spec.class, spec.key, &[unit_name.as_str().into()])?
            } else {
                catalog.lookup_class(spec.class, spec.key)?
            };
            values.insert(
                resource_id(spec.class, spec.key),
                plain_resource_text(&localized_label_text(
                    &value,
                    catalog.effective_locale().language.as_str(),
                    platform,
                )),
            );
        }
        let mut mnemonics = BTreeMap::new();
        for (class, key) in MNEMONIC_RESOURCES {
            let raw = catalog.lookup_class(class, key)?;
            if let Ok(key_stroke) = parse_key_stroke(&raw) {
                mnemonics.insert(resource_id(class, key), key_stroke);
            }
        }
        let mut actions = BTreeMap::new();
        for action in PLAN_DIALOG_ACTIONS {
            actions.insert(
                (*action).to_owned(),
                catalog.action_strings(HOME_PANE, action, os_name, platform)?,
            );
        }
        let (ok, ok_mnemonic) = jdk_button(
            &catalog,
            "OptionPane.okButton.textAndMnemonic",
            "OptionPane.okButtonText",
            "OK",
        );
        let (cancel, cancel_mnemonic) = jdk_button(
            &catalog,
            "OptionPane.cancelButton.textAndMnemonic",
            "OptionPane.cancelButtonText",
            "Cancel",
        );
        if let Some(mnemonic) = ok_mnemonic {
            mnemonics.insert("JOptionPane.ok".to_owned(), mnemonic);
        }
        if let Some(mnemonic) = cancel_mnemonic {
            mnemonics.insert("JOptionPane.cancel".to_owned(), mnemonic);
        }
        let apply = values
            .get(&resource_id(
                ADDITIONAL_PROPERTIES_PANEL,
                "modifyContentButton.text",
            ))
            .cloned()
            .unwrap_or_else(|| "Apply".to_owned());
        let wall_orientation = catalog.lookup_class(WALL_PANEL, "wallOrientationLabel.text")?;
        let (wall_orientation_start, wall_orientation_end, wall_orientation_description) =
            wall_orientation_parts(&wall_orientation);
        Ok(Self {
            language: catalog.selected_language().to_owned(),
            values,
            mnemonics,
            actions,
            formats: catalog.locale_formats(),
            unit,
            unit_name,
            square_meter_unit: catalog.lookup_class(LENGTH_UNIT, "squareMeterUnit")?,
            square_foot_unit: catalog.lookup_class(LENGTH_UNIT, "squareFootUnit")?,
            wall_orientation_start,
            wall_orientation_end,
            wall_orientation_description,
            ok,
            cancel,
            apply,
        })
    }

    #[must_use]
    pub fn language(&self) -> &str {
        &self.language
    }

    #[must_use]
    pub fn text(&self, class: &str, key: &str) -> &str {
        self.values
            .get(&resource_id(class, key))
            .map(String::as_str)
            .unwrap_or("")
    }

    #[must_use]
    pub fn mnemonic(&self, class: &str, key: &str) -> Option<&KeyStroke> {
        self.mnemonics.get(&resource_id(class, key))
    }

    #[must_use]
    pub fn action(&self, action: &str) -> Option<&ActionStrings> {
        self.actions.get(action)
    }

    #[must_use]
    pub fn format_text(&self, class: &str, key: &str, arguments: &[FormatArg<'_>]) -> String {
        let pattern = self.text(class, key);
        format_printf_locale(pattern, arguments, Default::default(), &self.formats)
            .unwrap_or_else(|_| pattern.to_owned())
    }

    #[must_use]
    pub fn validation_message(&self, error: &str) -> String {
        let field = if error.contains("Diameter") || error.contains("diameter") {
            self.text(COMPASS_PANEL, "diameterLabel.text")
        } else if error.contains("Latitude") || error.contains("latitude") {
            self.text(COMPASS_PANEL, "latitudeLabel.text")
        } else if error.contains("Longitude") || error.contains("longitude") {
            self.text(COMPASS_PANEL, "longitudeLabel.text")
        } else if error.contains("Time zone") {
            self.text(COMPASS_PANEL, "timeZoneLabel.text")
        } else if error.contains("Thickness") || error.contains("thickness") {
            self.text(WALL_PANEL, "thicknessLabel.text")
        } else if error.contains("Font size") {
            self.text(LABEL_PANEL, "fontSizeLabel.text")
        } else if error.contains("Text") || error.contains("label") {
            self.text(LABEL_PANEL, "textLabel.text")
        } else if error.contains("texture") {
            self.text(TEXTURE_CHOICE, "availableTexturesLabel.text")
        } else if error.contains("elevation") || error.contains("Elevation") {
            self.text(LABEL_PANEL, "elevationLabel.text")
        } else {
            ""
        };
        let title = self.text(HOME_PANE, "error.title");
        if field.is_empty() {
            title.to_owned()
        } else {
            format!("{title}: {}", field.trim_end_matches(':'))
        }
    }

    #[must_use]
    pub fn format_length(&self, centimeters: f32) -> String {
        let (value, min_fraction, max_fraction, unit) = match self.unit {
            PreferenceLengthUnit::Millimeter => {
                (f64::from(centimeters) * 10.0, 0, 0, self.unit_name.as_str())
            }
            PreferenceLengthUnit::Centimeter => {
                (f64::from(centimeters), 0, 1, self.unit_name.as_str())
            }
            PreferenceLengthUnit::Meter => (
                f64::from(centimeters) / 100.0,
                2,
                3,
                self.unit_name.as_str(),
            ),
            PreferenceLengthUnit::Inch | PreferenceLengthUnit::InchFraction => {
                return format_inches(centimeters, self.unit == PreferenceLengthUnit::Inch);
            }
            PreferenceLengthUnit::InchDecimals => {
                (f64::from(centimeters) / 2.54, 0, 3, self.unit_name.as_str())
            }
            PreferenceLengthUnit::FootDecimals => (
                f64::from(centimeters) / 30.48,
                0,
                3,
                self.unit_name.as_str(),
            ),
        };
        format!(
            "{} {unit}",
            self.formats
                .format_decimal(value, min_fraction, max_fraction, true)
        )
    }

    /// Java `LengthUnit#getName()` for the preference unit, i.e. the `%s`
    /// substituted into the `X (%s):`-style label patterns.
    #[must_use]
    pub const fn length_unit(&self) -> PreferenceLengthUnit {
        self.unit
    }

    pub fn length_unit_name(&self) -> &str {
        &self.unit_name
    }

    #[must_use]
    pub fn wall_orientation(&self) -> (&str, &str, &str) {
        (
            &self.wall_orientation_start,
            &self.wall_orientation_end,
            &self.wall_orientation_description,
        )
    }

    /// Java `LengthUnit#centimeterToUnit`: the value a spinner must show for a
    /// model length stored in centimeters.
    #[must_use]
    pub fn centimeter_to_unit(&self, centimeters: f32) -> f32 {
        centimeter_to_unit(self.unit, centimeters)
    }

    /// Java `LengthUnit#unitToCentimeter`: the model length for a value typed
    /// into a spinner.
    #[must_use]
    pub fn unit_to_centimeter(&self, value: f32) -> f32 {
        unit_to_centimeter(self.unit, value)
    }

    /// Java `LengthUnit#getMinimumLength()`, in centimeters.
    #[must_use]
    pub fn minimum_length_cm(&self) -> f32 {
        match self.unit {
            PreferenceLengthUnit::Inch
            | PreferenceLengthUnit::InchFraction
            | PreferenceLengthUnit::InchDecimals
            | PreferenceLengthUnit::FootDecimals => 0.125 * 2.54,
            _ => 0.1,
        }
    }

    /// Java `LengthUnit#getMaximumLength()`, in centimeters.
    #[must_use]
    pub fn maximum_length_cm(&self) -> f32 {
        match self.unit {
            PreferenceLengthUnit::Inch
            | PreferenceLengthUnit::InchFraction
            | PreferenceLengthUnit::InchDecimals
            | PreferenceLengthUnit::FootDecimals => 3280.0 * 30.48,
            _ => 100_000.0,
        }
    }

    /// Java `LengthUnit#getMaximumElevation()`, in centimeters.
    #[must_use]
    pub fn maximum_elevation_cm(&self) -> f32 {
        self.maximum_length_cm() / 10.0
    }

    /// Java `LengthUnit#getFormat()` maximum fraction digits, so a spinner
    /// shows `3.066` in meters rather than the raw float.
    #[must_use]
    pub const fn length_max_decimals(&self) -> usize {
        match self.unit {
            PreferenceLengthUnit::Millimeter => 0,
            PreferenceLengthUnit::Centimeter => 1,
            PreferenceLengthUnit::Meter => 3,
            PreferenceLengthUnit::Inch
            | PreferenceLengthUnit::InchFraction
            | PreferenceLengthUnit::InchDecimals
            | PreferenceLengthUnit::FootDecimals => 3,
        }
    }

    #[must_use]
    pub const fn length_min_decimals(&self) -> usize {
        match self.unit {
            PreferenceLengthUnit::Meter => 2,
            _ => 0,
        }
    }

    /// The spinner step Java gives a length field: `LengthUnit#getStepSize()`
    /// expressed in the display unit.
    #[must_use]
    pub fn length_step(&self) -> f32 {
        match self.unit {
            PreferenceLengthUnit::Millimeter => 1.0,
            PreferenceLengthUnit::Centimeter => 0.5,
            PreferenceLengthUnit::Meter => 0.005,
            PreferenceLengthUnit::Inch
            | PreferenceLengthUnit::InchFraction
            | PreferenceLengthUnit::InchDecimals => 0.125,
            PreferenceLengthUnit::FootDecimals => 0.0625,
        }
    }

    #[must_use]
    pub fn format_area(&self, square_centimeters: f32) -> String {
        if matches!(
            self.unit,
            PreferenceLengthUnit::Millimeter
                | PreferenceLengthUnit::Centimeter
                | PreferenceLengthUnit::Meter
        ) {
            format!(
                "{} {}",
                self.formats
                    .format_decimal(f64::from(square_centimeters) / 10_000.0, 0, 2, true),
                self.square_meter_unit
            )
        } else {
            format!(
                "{} {}",
                self.formats
                    .format_decimal(f64::from(square_centimeters) / 929.0304, 0, 0, true),
                self.square_foot_unit
            )
        }
    }

    #[cfg(test)]
    fn text_resource_count(&self) -> usize {
        self.values.len()
    }
}

fn resource_id(class: &str, key: &str) -> String {
    format!("{class}.{key}")
}

/// Java `LengthUnit#centimeterToUnit`.
#[must_use]
pub fn centimeter_to_unit(unit: PreferenceLengthUnit, centimeters: f32) -> f32 {
    match unit {
        PreferenceLengthUnit::Millimeter => centimeters * 10.0,
        PreferenceLengthUnit::Centimeter => centimeters,
        PreferenceLengthUnit::Meter => centimeters / 100.0,
        PreferenceLengthUnit::Inch
        | PreferenceLengthUnit::InchFraction
        | PreferenceLengthUnit::InchDecimals => centimeters / 2.54,
        PreferenceLengthUnit::FootDecimals => centimeters / 30.48,
    }
}

/// Java `LengthUnit#unitToCentimeter`.
#[must_use]
pub fn unit_to_centimeter(unit: PreferenceLengthUnit, value: f32) -> f32 {
    match unit {
        PreferenceLengthUnit::Millimeter => value / 10.0,
        PreferenceLengthUnit::Centimeter => value,
        PreferenceLengthUnit::Meter => value * 100.0,
        PreferenceLengthUnit::Inch
        | PreferenceLengthUnit::InchFraction
        | PreferenceLengthUnit::InchDecimals => value * 2.54,
        PreferenceLengthUnit::FootDecimals => value * 30.48,
    }
}

fn jdk_button(
    catalog: &I18nCatalog,
    modern_key: &str,
    legacy_key: &str,
    fallback: &str,
) -> (String, Option<KeyStroke>) {
    let value = catalog
        .lookup_family(JDK_BASIC, modern_key)
        .or_else(|_| catalog.lookup_family(JDK_BASIC, legacy_key))
        .unwrap_or_else(|_| fallback.to_owned());
    let mut text = String::new();
    let mut mnemonic = None;
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character == '&'
            && let Some(mnemonic_character) = characters.next()
        {
            text.push(mnemonic_character);
            mnemonic = Some(KeyStroke {
                modifiers: Vec::new(),
                kind: sh3d_i18n::KeyStrokeKind::Pressed,
                key: mnemonic_character.to_string(),
            });
        } else {
            text.push(character);
        }
    }
    (text, mnemonic)
}

fn wall_orientation_parts(value: &str) -> (String, String, String) {
    let bold_values = value
        .match_indices("<b>")
        .filter_map(|(start, _)| {
            let start = start + 3;
            let end = value[start..].find("</b>")? + start;
            Some(plain_resource_text(&value[start..end]))
        })
        .collect::<Vec<_>>();
    let description = value
        .rfind("rowspan=\"2\">")
        .map(|start| start + "rowspan=\"2\">".len())
        .and_then(|start| {
            let end = value[start..].find("</td>")? + start;
            Some(plain_resource_text(&value[start..end]))
        })
        .unwrap_or_else(|| plain_resource_text(value));
    (
        bold_values
            .first()
            .cloned()
            .unwrap_or_else(|| "Start".to_owned()),
        bold_values
            .get(1)
            .cloned()
            .unwrap_or_else(|| "End".to_owned()),
        description,
    )
}

fn plain_resource_text(value: &str) -> String {
    let mut output = String::new();
    let mut in_tag = false;
    for character in value.chars() {
        match character {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                if !output.ends_with(' ') && !output.ends_with('\n') {
                    output.push(' ');
                }
            }
            _ if !in_tag => output.push(character),
            _ => {}
        }
    }
    output.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_inches(centimeters: f32, foot_inch: bool) -> String {
    let negative = centimeters.is_sign_negative();
    let eighths = (centimeters.abs() / 2.54 * 8.0).round() as i64;
    let total_inches = eighths / 8;
    let remainder = (eighths % 8) as usize;
    let fraction = ["", "⅛", "¼", "⅜", "½", "⅝", "¾", "⅞"][remainder];
    let value = if foot_inch {
        let feet = total_inches / 12;
        let inches = total_inches % 12;
        if remainder == 0 && inches == 0 {
            format!("{feet}'")
        } else {
            format!("{feet}'{inches}{fraction}\"")
        }
    } else {
        format!("{total_inches}{fraction}\"")
    };
    if negative { format!("-{value}") } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_i18n::R9047_SUPPORTED_LANGUAGES;

    fn source_root() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src")
    }

    #[test]
    fn wall_orientation_copy_is_extracted_from_java_html() {
        let localization = PlanDialogLocalization::load(
            &source_root(),
            "en",
            PreferenceLengthUnit::Meter,
            "Windows 11",
            LabelPlatform::Other,
        )
        .unwrap();
        let (start, end, description) = localization.wall_orientation();
        assert_eq!(start, "Start");
        assert_eq!(end, "End");
        assert_eq!(
            description,
            "The left side of a wall is at left, when you go through the wall from its start point to its end point."
        );
    }

    #[test]
    fn every_supported_locale_loads_complete_plan_dialog_resources() {
        let english = PlanDialogLocalization::load(
            &source_root(),
            "en",
            PreferenceLengthUnit::Centimeter,
            "Windows 11",
            LabelPlatform::Other,
        )
        .unwrap();
        for language in R9047_SUPPORTED_LANGUAGES {
            let localization = PlanDialogLocalization::load(
                &source_root(),
                language,
                PreferenceLengthUnit::Centimeter,
                "Windows 11",
                LabelPlatform::Other,
            )
            .unwrap_or_else(|error| panic!("{language}: {error}"));
            assert_eq!(
                localization.text_resource_count(),
                TEXT_RESOURCES.len(),
                "{language}"
            );
            assert!(!localization.ok.is_empty(), "{language}");
            assert!(!localization.cancel.is_empty(), "{language}");
            for (class, key) in MNEMONIC_RESOURCES {
                assert!(
                    localization.mnemonic(class, key).is_some(),
                    "{language}: {class}.{key}"
                );
            }
            for action in PLAN_DIALOG_ACTIONS {
                let strings = localization.action(action).unwrap();
                assert!(strings.name.is_some(), "{language}: {action}");
                assert!(strings.mnemonic.is_some(), "{language}: {action} mnemonic");
                let english_strings = english.action(action).unwrap();
                if english_strings.short_description.is_some() {
                    assert!(
                        strings.short_description.is_some(),
                        "{language}: {action} tooltip"
                    );
                }
                if english_strings.accelerator.is_some() {
                    assert!(
                        strings.accelerator.is_some(),
                        "{language}: {action} accelerator"
                    );
                }
            }
        }
    }

    #[test]
    fn resource_adapter_matches_catalog_across_all_java_locales() {
        for language in R9047_SUPPORTED_LANGUAGES {
            let catalog = I18nCatalog::from_directory(
                source_root(),
                language,
                Some("US"),
                I18nLimits::default(),
            )
            .unwrap();
            let localization = PlanDialogLocalization::load(
                &source_root(),
                language,
                PreferenceLengthUnit::Centimeter,
                "Windows 11",
                LabelPlatform::Other,
            )
            .unwrap();
            for spec in TEXT_RESOURCES.iter().filter(|spec| !spec.unit) {
                assert_eq!(
                    localization.text(spec.class, spec.key),
                    plain_resource_text(&catalog.lookup_class(spec.class, spec.key).unwrap()),
                    "{language}: {}.{}",
                    spec.class,
                    spec.key
                );
            }
        }
    }

    #[test]
    fn every_preference_unit_uses_the_java_length_unit_resource() {
        let catalog =
            I18nCatalog::from_directory(source_root(), "ru", Some("US"), I18nLimits::default())
                .unwrap();
        for (unit, unit_key) in [
            (PreferenceLengthUnit::Millimeter, "millimeterUnit"),
            (PreferenceLengthUnit::Centimeter, "centimeterUnit"),
            (PreferenceLengthUnit::Meter, "meterUnit"),
            (PreferenceLengthUnit::Inch, "inchUnit"),
            (PreferenceLengthUnit::InchFraction, "inchUnit"),
            (PreferenceLengthUnit::InchDecimals, "inchUnit"),
            (PreferenceLengthUnit::FootDecimals, "footUnit"),
        ] {
            let localization = PlanDialogLocalization::load(
                &source_root(),
                "ru",
                unit,
                "Windows 11",
                LabelPlatform::Other,
            )
            .unwrap();
            let expected = catalog
                .format_class(
                    COMPASS_PANEL,
                    "xLabel.text",
                    &[catalog
                        .lookup_class(LENGTH_UNIT, unit_key)
                        .unwrap()
                        .as_str()
                        .into()],
                )
                .unwrap();
            assert_eq!(localization.text(COMPASS_PANEL, "xLabel.text"), expected);
        }
    }

    #[test]
    fn plan_action_resource_coverage_includes_metadata_and_shortcuts() {
        let localization = PlanDialogLocalization::load(
            &source_root(),
            "en",
            PreferenceLengthUnit::Centimeter,
            "Windows 11",
            LabelPlatform::Other,
        )
        .unwrap();
        assert_eq!(PLAN_DIALOG_ACTIONS.len(), 83);
        for action in PLAN_DIALOG_ACTIONS {
            let strings = localization.action(action).unwrap();
            assert!(strings.name.as_deref().is_some_and(|name| !name.is_empty()));
            assert!(
                strings.mnemonic.is_some(),
                "{action} is missing its Java mnemonic"
            );
        }
        for action in [
            "MODIFY_WALL",
            "MODIFY_ROOM",
            "MODIFY_POLYLINE",
            "MODIFY_DIMENSION_LINE",
            "MODIFY_LEVEL",
            "MODIFY_OBSERVER",
            "MODIFY_3D_ATTRIBUTES",
        ] {
            assert!(
                localization.action(action).unwrap().accelerator.is_some(),
                "{action} is missing its Java accelerator"
            );
        }
    }

    #[test]
    fn java_oracle_fixture_matches_all_nineteen_locales() {
        let fixture = include_str!("../../sh3d-i18n/tests/fixtures/java_plan_dialog_i18n.tsv");
        let lines = fixture.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), R9047_SUPPORTED_LANGUAGES.len());
        for line in lines {
            let fields = line.split('\t').collect::<Vec<_>>();
            assert_eq!(fields.len(), 30);
            let language = fields[1];
            let localization = PlanDialogLocalization::load(
                &source_root(),
                language,
                PreferenceLengthUnit::Centimeter,
                "Windows 11",
                LabelPlatform::Other,
            )
            .unwrap();
            for (actual, expected) in [
                (localization.text(COMPASS_PANEL, "compass.title"), fields[2]),
                (localization.text(WALL_PANEL, "wall.title"), fields[3]),
                (localization.text(ROOM_PANEL, "room.title"), fields[4]),
                (
                    localization.text(POLYLINE_PANEL, "polyline.title"),
                    fields[5],
                ),
                (
                    localization.text(DIMENSION_LINE_PANEL, "dimensionLineModification.title"),
                    fields[6],
                ),
                (
                    localization.text(LABEL_PANEL, "labelModification.title"),
                    fields[7],
                ),
                (
                    localization.text(LABEL_PANEL, "labelCreation.title"),
                    fields[8],
                ),
                (
                    localization.text(HOME_3D_ATTRIBUTES_PANEL, "home3DAttributes.title"),
                    fields[9],
                ),
                (localization.text(LEVEL_PANEL, "level.title"), fields[10]),
                (
                    localization.text(OBSERVER_CAMERA_PANEL, "observerCamera.title"),
                    fields[11],
                ),
                (
                    localization.text(BACKGROUND_IMAGE_CONTROLLER, "wizard.title"),
                    fields[12],
                ),
                (
                    localization.text(HOME_PANE, "SELECT_OBJECT_MENU.Name"),
                    fields[13],
                ),
                (
                    localization.text(HOME_PANE, "selectObject.wall"),
                    fields[14],
                ),
                (localization.text(COMPASS_PANEL, "xLabel.text"), fields[15]),
                (
                    localization
                        .action("MODIFY_WALL")
                        .unwrap()
                        .name
                        .as_deref()
                        .unwrap(),
                    fields[17],
                ),
                (
                    localization
                        .action("MODIFY_WALL")
                        .unwrap()
                        .mnemonic_raw
                        .as_deref()
                        .unwrap(),
                    fields[18],
                ),
                (
                    localization
                        .action("MODIFY_WALL")
                        .unwrap()
                        .accelerator_raw
                        .as_deref()
                        .unwrap(),
                    fields[19],
                ),
            ] {
                assert_eq!(actual, expected, "{language}");
            }
            assert_eq!(
                localization
                    .mnemonic(COMPASS_PANEL, "xLabel.mnemonic")
                    .unwrap()
                    .key,
                fields[16],
                "{language}"
            );
            assert_eq!(localization.ok, fields[20], "{language}");
            assert_eq!(localization.cancel, fields[21], "{language}");
            for (actual, expected) in [
                (
                    localization.text(HOME_PANE, "NoStoredPointOfView"),
                    fields[22],
                ),
                (
                    localization.text(HOME_PANE, "showStoreCameraDialog.title"),
                    fields[23],
                ),
                (
                    localization.text(HOME_PANE, "showStoreCameraDialog.message"),
                    fields[24],
                ),
                (
                    localization.text(HOME_PANE, "showDeletedCamerasDialog.title"),
                    fields[25],
                ),
                (
                    localization.text(HOME_PANE, "showDeletedCamerasDialog.message"),
                    fields[26],
                ),
                (
                    localization.text(HOME_PANE, "confirmDeleteCameras.message"),
                    fields[27],
                ),
                (
                    localization.text(HOME_PANE, "confirmDeleteCameras.delete"),
                    fields[28],
                ),
                (
                    localization.text(HOME_PANE, "confirmDeleteCameras.cancel"),
                    fields[29],
                ),
            ] {
                assert_eq!(actual, expected, "{language}");
            }
        }
    }

    #[test]
    fn unsupported_locale_falls_back_to_java_english_bundle() {
        let localization = PlanDialogLocalization::load(
            &source_root(),
            "ko_KR",
            PreferenceLengthUnit::Centimeter,
            "Windows 11",
            LabelPlatform::Other,
        )
        .unwrap();
        assert_eq!(localization.language(), "en");
        assert_eq!(
            localization.text(COMPASS_PANEL, "compass.title"),
            "Modify compass"
        );
    }
}
