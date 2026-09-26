//! Source-derived property edits for polylines, dimension lines, and labels.

use crate::home_furniture_controller::EditValue;
use sh3d_core::{
    DimensionLine, Home, Label, ObjectId, Polyline, PolylineArrowStyle, PolylineCapStyle,
    PolylineDashStyle, PolylineJoinStyle, TextAlignment, TextStyle,
};
use sh3d_undo::{ContextEdit, ContextUndoHistory};
use std::error::Error;
use std::fmt;

pub const POLYLINE_UNDO_MODIFY_KEY: &str = "PolylineController.undoModifyPolylinesName";
pub const DIMENSION_LINE_UNDO_MODIFY_KEY: &str =
    "DimensionLineController.undoModifyDimensionLinesName";
pub const LABEL_UNDO_MODIFY_KEY: &str = "LabelController.undoModifyLabelsName";

/// Java's non-room default from `UserPreferences.getDefaultTextStyle`.
pub const DEFAULT_PLAN_TEXT_FONT_SIZE: f32 = 18.0;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PolylineModification {
    pub thickness: EditValue<f32>,
    pub cap_style: EditValue<PolylineCapStyle>,
    pub join_style: EditValue<PolylineJoinStyle>,
    pub dash_style: EditValue<PolylineDashStyle>,
    /// Used only together with `Set(PolylineDashStyle::Customized)`.
    pub dash_pattern: EditValue<Vec<f32>>,
    pub dash_offset: EditValue<f32>,
    pub start_arrow_style: EditValue<PolylineArrowStyle>,
    pub end_arrow_style: EditValue<PolylineArrowStyle>,
    pub color: EditValue<u32>,
    /// `None` is Java's `setVisibleIn3D(false)`; `Some` enables 3D and sets elevation.
    pub elevation: EditValue<Option<f32>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DimensionLineModification {
    pub x_start: EditValue<f32>,
    pub y_start: EditValue<f32>,
    pub elevation_start: EditValue<f32>,
    pub x_end: EditValue<f32>,
    pub y_end: EditValue<f32>,
    pub elevation_end: EditValue<f32>,
    pub offset: EditValue<f32>,
    pub length_font_size: EditValue<f32>,
    /// Java's modification dialog can set a color but can't clear it.
    pub color: EditValue<u32>,
    pub visible_in_3d: EditValue<bool>,
    /// Radians, matching the Java model and `DimensionLine.pitch`.
    pub pitch: EditValue<f32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LabelModification {
    /// Blank text is ignored, matching `modifyLabels`.
    pub text: EditValue<String>,
    pub alignment: EditValue<TextAlignment>,
    /// `Set(None)` explicitly selects the default system font.
    pub font_name: EditValue<Option<String>>,
    pub font_size: EditValue<f32>,
    /// Java's modification dialog can set a color but can't clear it.
    pub color: EditValue<u32>,
    /// `None` disables 3D display; `Some` enables it and supplies the pitch in radians.
    pub pitch: EditValue<Option<f32>>,
    pub elevation: EditValue<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanObjectControllerError {
    InvalidThickness,
    InvalidDashPattern,
    InvalidFontSize,
    NonFiniteValue,
}

impl fmt::Display for PlanObjectControllerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidThickness => "polyline thickness must be positive and finite",
            Self::InvalidDashPattern => "polyline dash pattern values must be positive and finite",
            Self::InvalidFontSize => "text font size must be positive and finite",
            Self::NonFiniteValue => "edited numeric values must be finite",
        })
    }
}

impl Error for PlanObjectControllerError {}

pub struct PolylineController;

impl PolylineController {
    pub fn modify_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        modification: &PolylineModification,
    ) -> Result<usize, PlanObjectControllerError> {
        validate_polyline_modification(modification)?;
        let selected = selected_ids(home, |id| {
            home.polylines.iter().any(|polyline| polyline.id == *id)
        });
        if selected.is_empty() {
            return Ok(0);
        }

        let before = PolylineState::capture(home);
        for id in &selected {
            let polyline = home
                .polylines
                .iter_mut()
                .find(|polyline| polyline.id == *id)
                .expect("selected polyline came from the same collection");
            apply_polyline_modification(polyline, modification);
        }
        home.modified = true;
        let after = PolylineState::capture(home);
        history.post_edit(PolylineStateEdit { before, after });
        Ok(selected.len())
    }
}

pub type PolylineEditController = PolylineController;

pub struct DimensionLineController;

impl DimensionLineController {
    pub fn modify_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        modification: &DimensionLineModification,
    ) -> Result<usize, PlanObjectControllerError> {
        validate_dimension_line_modification(modification)?;
        let selected = selected_ids(home, |id| {
            home.dimension_lines
                .iter()
                .any(|dimension_line| dimension_line.id == *id)
        });
        if selected.is_empty() {
            return Ok(0);
        }

        let before = DimensionLineState::capture(home);
        for id in &selected {
            let dimension_line = home
                .dimension_lines
                .iter_mut()
                .find(|dimension_line| dimension_line.id == *id)
                .expect("selected dimension line came from the same collection");
            apply_dimension_line_modification(dimension_line, modification);
        }
        home.modified = true;
        let after = DimensionLineState::capture(home);
        history.post_edit(DimensionLineStateEdit { before, after });
        Ok(selected.len())
    }
}

pub type DimensionLineEditController = DimensionLineController;

pub struct LabelController;

impl LabelController {
    pub fn modify_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        modification: &LabelModification,
    ) -> Result<usize, PlanObjectControllerError> {
        validate_label_modification(modification)?;
        let selected = selected_ids(home, |id| home.labels.iter().any(|label| label.id == *id));
        if selected.is_empty() {
            return Ok(0);
        }

        let before = LabelState::capture(home);
        for id in &selected {
            let label = home
                .labels
                .iter_mut()
                .find(|label| label.id == *id)
                .expect("selected label came from the same collection");
            apply_label_modification(label, modification);
        }
        home.modified = true;
        let after = LabelState::capture(home);
        history.post_edit(LabelStateEdit { before, after });
        Ok(selected.len())
    }
}

pub type LabelEditController = LabelController;

fn selected_ids(home: &Home, predicate: impl Fn(&ObjectId) -> bool) -> Vec<ObjectId> {
    home.selected_item_ids()
        .iter()
        .filter(|id| predicate(id))
        .cloned()
        .collect()
}

fn validate_polyline_modification(
    modification: &PolylineModification,
) -> Result<(), PlanObjectControllerError> {
    if matches!(&modification.thickness, EditValue::Set(value) if !value.is_finite() || *value <= 0.0)
    {
        return Err(PlanObjectControllerError::InvalidThickness);
    }
    if matches!(&modification.dash_pattern, EditValue::Set(pattern)
        if pattern.is_empty() || pattern.iter().any(|value| !value.is_finite() || *value <= 0.0))
    {
        return Err(PlanObjectControllerError::InvalidDashPattern);
    }
    validate_finite(&modification.dash_offset)?;
    if let EditValue::Set(Some(elevation)) = &modification.elevation
        && !elevation.is_finite()
    {
        return Err(PlanObjectControllerError::NonFiniteValue);
    }
    Ok(())
}

fn validate_dimension_line_modification(
    modification: &DimensionLineModification,
) -> Result<(), PlanObjectControllerError> {
    for value in [
        &modification.x_start,
        &modification.y_start,
        &modification.elevation_start,
        &modification.x_end,
        &modification.y_end,
        &modification.elevation_end,
        &modification.offset,
        &modification.pitch,
    ] {
        validate_finite(value)?;
    }
    validate_font_size(&modification.length_font_size)
}

fn validate_label_modification(
    modification: &LabelModification,
) -> Result<(), PlanObjectControllerError> {
    validate_font_size(&modification.font_size)?;
    validate_finite(&modification.elevation)?;
    if let EditValue::Set(Some(pitch)) = &modification.pitch
        && !pitch.is_finite()
    {
        return Err(PlanObjectControllerError::NonFiniteValue);
    }
    Ok(())
}

fn validate_finite(value: &EditValue<f32>) -> Result<(), PlanObjectControllerError> {
    if matches!(value, EditValue::Set(value) if !value.is_finite()) {
        Err(PlanObjectControllerError::NonFiniteValue)
    } else {
        Ok(())
    }
}

fn validate_font_size(value: &EditValue<f32>) -> Result<(), PlanObjectControllerError> {
    if matches!(value, EditValue::Set(value) if !value.is_finite() || *value <= 0.0) {
        Err(PlanObjectControllerError::InvalidFontSize)
    } else {
        Ok(())
    }
}

fn apply_polyline_modification(polyline: &mut Polyline, edit: &PolylineModification) {
    if let EditValue::Set(value) = edit.thickness {
        polyline.thickness = value;
    }
    if let EditValue::Set(value) = edit.cap_style {
        polyline.cap_style = value;
    }
    if let EditValue::Set(value) = edit.join_style {
        polyline.join_style = value;
    }
    if let EditValue::Set(value) = edit.dash_style {
        polyline.dash_style = value;
        if value != PolylineDashStyle::Customized {
            polyline.dash_pattern = None;
        }
    }
    if matches!(
        edit.dash_style,
        EditValue::Set(PolylineDashStyle::Customized)
    ) && let EditValue::Set(pattern) = &edit.dash_pattern
    {
        polyline.dash_pattern = Some(pattern.clone());
    }
    if let EditValue::Set(value) = edit.dash_offset {
        polyline.dash_offset = if polyline.dash_style == PolylineDashStyle::Solid {
            0.0
        } else {
            value
        };
    }
    if let EditValue::Set(value) = edit.start_arrow_style {
        polyline.start_arrow_style = value;
    }
    if let EditValue::Set(value) = edit.end_arrow_style {
        polyline.end_arrow_style = value;
    }
    if let EditValue::Set(value) = edit.color {
        polyline.color = value;
    }
    if let EditValue::Set(value) = edit.elevation {
        polyline.elevation = value;
    }
}

fn apply_dimension_line_modification(
    dimension_line: &mut DimensionLine,
    edit: &DimensionLineModification,
) {
    if let EditValue::Set(value) = edit.x_start {
        dimension_line.x_start = value;
    }
    if let EditValue::Set(value) = edit.y_start {
        dimension_line.y_start = value;
    }
    if let EditValue::Set(value) = edit.elevation_start {
        if matches!(edit.elevation_end, EditValue::Keep) {
            let old_start = dimension_line.elevation_start;
            dimension_line.elevation_end = if is_elevation_dimension_line(dimension_line) {
                value + dimension_line.elevation_end - old_start
            } else {
                value
            };
        }
        dimension_line.elevation_start = value;
    }
    if let EditValue::Set(value) = edit.x_end {
        dimension_line.x_end = value;
    }
    if let EditValue::Set(value) = edit.y_end {
        dimension_line.y_end = value;
    }
    if let EditValue::Set(value) = edit.elevation_end {
        dimension_line.elevation_end = value;
    }
    if let EditValue::Set(value) = edit.offset {
        dimension_line.offset = value;
    }
    if let EditValue::Set(value) = edit.length_font_size {
        let mut style = style_or_default(dimension_line.length_style.as_ref());
        style.font_size = value;
        dimension_line.length_style = Some(style);
    }
    if let EditValue::Set(value) = edit.color {
        dimension_line.color = Some(value);
    }
    if let EditValue::Set(value) = edit.visible_in_3d {
        dimension_line.visible_in_3d = value;
    }
    if let EditValue::Set(value) = edit.pitch {
        dimension_line.pitch = value;
    }
}

fn is_elevation_dimension_line(dimension_line: &DimensionLine) -> bool {
    dimension_line.x_start == dimension_line.x_end
        && dimension_line.y_start == dimension_line.y_end
        && dimension_line.elevation_start != dimension_line.elevation_end
}

fn apply_label_modification(label: &mut Label, edit: &LabelModification) {
    if let EditValue::Set(value) = &edit.text
        && !value.trim().is_empty()
    {
        label.text.clone_from(value);
    }
    if let EditValue::Set(value) = edit.alignment {
        let mut style = style_or_default(label.style.as_ref());
        style.alignment = value;
        label.style = Some(style);
    }
    if let EditValue::Set(value) = &edit.font_name {
        let mut style = style_or_default(label.style.as_ref());
        style.font_name.clone_from(value);
        label.style = Some(style);
    }
    if let EditValue::Set(value) = edit.font_size {
        let mut style = style_or_default(label.style.as_ref());
        style.font_size = value;
        label.style = Some(style);
    }
    if let EditValue::Set(value) = edit.color {
        label.color = Some(value);
    }
    if let EditValue::Set(value) = edit.pitch {
        label.pitch = value;
        if value.is_some() && label.style.is_none() {
            label.style = Some(default_text_style());
        }
    }
    if let EditValue::Set(value) = edit.elevation {
        label.elevation = value;
    }
}

fn style_or_default(style: Option<&TextStyle>) -> TextStyle {
    style.cloned().unwrap_or_else(default_text_style)
}

fn default_text_style() -> TextStyle {
    TextStyle {
        font_name: None,
        font_size: DEFAULT_PLAN_TEXT_FONT_SIZE,
        bold: false,
        italic: false,
        alignment: TextAlignment::Center,
    }
}

macro_rules! collection_state {
    ($state:ident, $edit:ident, $item:ty, $field:ident, $key:expr) => {
        #[derive(Debug, Clone, PartialEq)]
        struct $state {
            items: Vec<$item>,
            selection: Vec<ObjectId>,
            base_plan_locked: bool,
            all_levels_selection: bool,
        }

        impl $state {
            fn capture(home: &Home) -> Self {
                Self {
                    items: home.$field.clone(),
                    selection: home.selected_item_ids().to_vec(),
                    base_plan_locked: home.base_plan_locked,
                    all_levels_selection: home.all_levels_selection,
                }
            }

            fn apply(&self, home: &mut Home) {
                home.$field.clone_from(&self.items);
                home.base_plan_locked = self.base_plan_locked;
                home.all_levels_selection = self.all_levels_selection;
                home.set_selected_items(self.selection.clone());
                home.modified = true;
            }
        }

        struct $edit {
            before: $state,
            after: $state,
        }

        impl ContextEdit<Home> for $edit {
            fn undo(&mut self, home: &mut Home) {
                self.before.apply(home);
            }

            fn redo(&mut self, home: &mut Home) {
                self.after.apply(home);
            }

            fn presentation_key(&self) -> &str {
                $key
            }
        }
    };
}

collection_state!(
    PolylineState,
    PolylineStateEdit,
    Polyline,
    polylines,
    POLYLINE_UNDO_MODIFY_KEY
);
collection_state!(
    DimensionLineState,
    DimensionLineStateEdit,
    DimensionLine,
    dimension_lines,
    DIMENSION_LINE_UNDO_MODIFY_KEY
);
collection_state!(
    LabelState,
    LabelStateEdit,
    Label,
    labels,
    LABEL_UNDO_MODIFY_KEY
);

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::Room;
    use sh3d_io::{read_home, read_home_xml};
    use std::cell::Cell;
    use std::fs::File;
    use std::io::BufReader;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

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

    fn official_polyline_home() -> Home {
        read_home_xml(BufReader::new(
            File::open(repository_root().join(
                "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources/examples/2BedroomHouseWithBasement.xml",
            ))
            .unwrap(),
        ))
        .unwrap()
        .home
    }

    fn mixed_selection(home: &Home, edited_id: ObjectId) -> Vec<ObjectId> {
        let other = home
            .rooms
            .first()
            .map(|room: &Room| room.id.clone())
            .or_else(|| home.walls.first().map(|wall| wall.id.clone()))
            .expect("official fixture has a non-annotation selectable");
        vec![other, edited_id]
    }

    #[test]
    fn official_polyline_edit_roundtrips_all_dialog_fields_and_preserves_owned_state() {
        let mut home = official_polyline_home();
        let id = home.polylines.first().unwrap().id.clone();
        let original_points = home.polylines[0].points.clone();
        let original_closed_path = home.polylines[0].closed_path;
        let original_level = home.polylines[0].level_id.clone();
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        home.set_selected_items(mixed_selection(&home, id.clone()));
        let before = PolylineState::capture(&home);
        let selection_events = Rc::new(Cell::new(0));
        let listener_events = Rc::clone(&selection_events);
        home.add_selection_listener(move |_| listener_events.set(listener_events.get() + 1));
        let mut history = ContextUndoHistory::new();

        let count = PolylineController::modify_selected(
            &mut home,
            &mut history,
            &PolylineModification {
                thickness: EditValue::Set(7.5),
                cap_style: EditValue::Set(PolylineCapStyle::Round),
                join_style: EditValue::Set(PolylineJoinStyle::Curved),
                dash_style: EditValue::Set(PolylineDashStyle::Customized),
                dash_pattern: EditValue::Set(vec![2.0, 3.0, 4.0]),
                dash_offset: EditValue::Set(0.25),
                start_arrow_style: EditValue::Set(PolylineArrowStyle::Disc),
                end_arrow_style: EditValue::Set(PolylineArrowStyle::Open),
                color: EditValue::Set(0xFF_12_34_56),
                elevation: EditValue::Set(Some(42.0)),
            },
        )
        .unwrap();

        assert_eq!(count, 1);
        assert_eq!(selection_events.get(), 0);
        let line = home.polylines.iter().find(|line| line.id == id).unwrap();
        assert_eq!(line.thickness, 7.5);
        assert_eq!(line.cap_style, PolylineCapStyle::Round);
        assert_eq!(line.join_style, PolylineJoinStyle::Curved);
        assert_eq!(line.dash_style, PolylineDashStyle::Customized);
        assert_eq!(line.dash_pattern.as_deref(), Some(&[2.0, 3.0, 4.0][..]));
        assert_eq!(line.dash_offset, 0.25);
        assert_eq!(line.start_arrow_style, PolylineArrowStyle::Disc);
        assert_eq!(line.end_arrow_style, PolylineArrowStyle::Open);
        assert_eq!(line.color, 0xFF_12_34_56);
        assert_eq!(line.elevation, Some(42.0));
        assert_eq!(line.points, original_points);
        assert_eq!(line.closed_path, original_closed_path);
        assert_eq!(line.level_id, original_level);
        assert_eq!(home.selected_item_ids(), before.selection);
        assert!(home.base_plan_locked);
        assert!(home.all_levels_selection);
        assert_eq!(
            history.undo_presentation_key(),
            Some(POLYLINE_UNDO_MODIFY_KEY)
        );
        let after = PolylineState::capture(&home);

        history.undo(&mut home).unwrap();
        assert_eq!(selection_events.get(), 1);
        assert_eq!(PolylineState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(selection_events.get(), 2);
        assert_eq!(PolylineState::capture(&home), after);
    }

    #[test]
    fn polyline_non_custom_dash_clears_pattern_and_solid_zeros_offset() {
        let mut home = official_polyline_home();
        let id = home.polylines[0].id.clone();
        home.polylines[0].dash_style = PolylineDashStyle::Customized;
        home.polylines[0].dash_pattern = Some(vec![2.0, 1.0]);
        home.polylines[0].dash_offset = 0.75;
        home.set_selected_items(vec![id]);
        let mut history = ContextUndoHistory::new();
        PolylineController::modify_selected(
            &mut home,
            &mut history,
            &PolylineModification {
                dash_style: EditValue::Set(PolylineDashStyle::Solid),
                dash_offset: EditValue::Set(0.9),
                ..PolylineModification::default()
            },
        )
        .unwrap();
        assert_eq!(home.polylines[0].dash_style, PolylineDashStyle::Solid);
        assert!(home.polylines[0].dash_pattern.is_none());
        assert_eq!(home.polylines[0].dash_offset, 0.0);
    }

    #[test]
    fn official_dimension_line_edit_roundtrips_and_derives_only_font_size() {
        let mut home = official_home();
        let id = home.dimension_lines[0].id.clone();
        let preserved_end_mark = home.dimension_lines[0].end_mark_size;
        let preserved_level = home.dimension_lines[0].level_id.clone();
        home.dimension_lines[0].length_style = Some(TextStyle {
            font_name: Some("Serif".into()),
            font_size: 10.0,
            bold: true,
            italic: true,
            alignment: TextAlignment::Right,
        });
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        home.set_selected_items(mixed_selection(&home, id.clone()));
        let before = DimensionLineState::capture(&home);
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            DimensionLineController::modify_selected(
                &mut home,
                &mut history,
                &DimensionLineModification {
                    x_start: EditValue::Set(1.0),
                    y_start: EditValue::Set(2.0),
                    elevation_start: EditValue::Set(3.0),
                    x_end: EditValue::Set(4.0),
                    y_end: EditValue::Set(5.0),
                    elevation_end: EditValue::Set(6.0),
                    offset: EditValue::Set(-30.0),
                    length_font_size: EditValue::Set(24.0),
                    color: EditValue::Set(0xFF_65_43_21),
                    visible_in_3d: EditValue::Set(true),
                    pitch: EditValue::Set(-0.75),
                },
            )
            .unwrap(),
            1
        );
        let line = home
            .dimension_lines
            .iter()
            .find(|line| line.id == id)
            .unwrap();
        assert_eq!(
            (
                line.x_start,
                line.y_start,
                line.elevation_start,
                line.x_end,
                line.y_end,
                line.elevation_end
            ),
            (1.0, 2.0, 3.0, 4.0, 5.0, 6.0)
        );
        assert_eq!(line.offset, -30.0);
        assert_eq!(
            line.length_style,
            Some(TextStyle {
                font_name: Some("Serif".into()),
                font_size: 24.0,
                bold: true,
                italic: true,
                alignment: TextAlignment::Right,
            })
        );
        assert_eq!(line.color, Some(0xFF_65_43_21));
        assert!(line.visible_in_3d);
        assert_eq!(line.pitch, -0.75);
        assert_eq!(line.end_mark_size, preserved_end_mark);
        assert_eq!(line.level_id, preserved_level);
        assert_eq!(
            history.undo_presentation_key(),
            Some(DIMENSION_LINE_UNDO_MODIFY_KEY)
        );
        let after = DimensionLineState::capture(&home);
        history.undo(&mut home).unwrap();
        assert_eq!(DimensionLineState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(DimensionLineState::capture(&home), after);
    }

    #[test]
    fn elevation_start_preserves_vertical_span_but_flattens_plan_line() {
        let mut home = official_home();
        let mut vertical = home.dimension_lines[0].clone();
        vertical.id = "vertical-derived".into();
        vertical.x_start = 10.0;
        vertical.x_end = 10.0;
        vertical.y_start = 20.0;
        vertical.y_end = 20.0;
        vertical.elevation_start = 30.0;
        vertical.elevation_end = 80.0;
        let mut plan = vertical.clone();
        plan.id = "plan-derived".into();
        plan.x_end = 40.0;
        home.dimension_lines = vec![vertical, plan];
        home.set_selected_items(vec!["vertical-derived".into(), "plan-derived".into()]);
        let mut history = ContextUndoHistory::new();

        DimensionLineController::modify_selected(
            &mut home,
            &mut history,
            &DimensionLineModification {
                elevation_start: EditValue::Set(100.0),
                ..DimensionLineModification::default()
            },
        )
        .unwrap();

        assert_eq!(home.dimension_lines[0].elevation_end, 150.0);
        assert_eq!(home.dimension_lines[1].elevation_end, 100.0);
    }

    #[test]
    fn official_label_edit_roundtrips_style_and_preserves_non_dialog_fields() {
        let mut home = official_home();
        let id = home.labels[0].id.clone();
        let original_x = home.labels[0].x;
        let original_y = home.labels[0].y;
        let original_angle = home.labels[0].angle;
        let original_outline = home.labels[0].outline_color;
        let original_level = home.labels[0].level_id.clone();
        home.labels[0].style = Some(TextStyle {
            font_name: Some("Old font".into()),
            font_size: 9.0,
            bold: true,
            italic: true,
            alignment: TextAlignment::Left,
        });
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        home.set_selected_items(mixed_selection(&home, id.clone()));
        let before = LabelState::capture(&home);
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            LabelController::modify_selected(
                &mut home,
                &mut history,
                &LabelModification {
                    text: EditValue::Set("Edited fixture label".into()),
                    alignment: EditValue::Set(TextAlignment::Right),
                    font_name: EditValue::Set(None),
                    font_size: EditValue::Set(22.0),
                    color: EditValue::Set(0xFF_11_22_33),
                    pitch: EditValue::Set(Some(0.4)),
                    elevation: EditValue::Set(16.0),
                },
            )
            .unwrap(),
            1
        );
        let label = home.labels.iter().find(|label| label.id == id).unwrap();
        assert_eq!(label.text, "Edited fixture label");
        assert_eq!(
            label.style,
            Some(TextStyle {
                font_name: None,
                font_size: 22.0,
                bold: true,
                italic: true,
                alignment: TextAlignment::Right,
            })
        );
        assert_eq!(label.color, Some(0xFF_11_22_33));
        assert_eq!(label.pitch, Some(0.4));
        assert_eq!(label.elevation, 16.0);
        assert_eq!((label.x, label.y), (original_x, original_y));
        assert_eq!(label.angle, original_angle);
        assert_eq!(label.outline_color, original_outline);
        assert_eq!(label.level_id, original_level);
        assert_eq!(home.selected_item_ids(), before.selection);
        assert!(home.base_plan_locked);
        assert!(home.all_levels_selection);
        assert_eq!(history.undo_presentation_key(), Some(LABEL_UNDO_MODIFY_KEY));
        let after = LabelState::capture(&home);
        history.undo(&mut home).unwrap();
        assert_eq!(LabelState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(LabelState::capture(&home), after);
    }

    #[test]
    fn mixed_selection_keep_and_default_style_semantics_are_independent() {
        let mut home = official_home();
        let mut second = home.labels[0].clone();
        second.id = "derived-label".into();
        second.text = "Second".into();
        second.style = None;
        home.labels[0].text = "First".into();
        home.labels[0].style = None;
        home.labels.push(second);
        let ids = [home.labels[0].id.clone(), home.labels[1].id.clone()];
        home.set_selected_items(vec![ids[1].clone(), ids[0].clone()]);
        let mut history = ContextUndoHistory::new();
        LabelController::modify_selected(
            &mut home,
            &mut history,
            &LabelModification {
                alignment: EditValue::Set(TextAlignment::Left),
                pitch: EditValue::Set(Some(0.5)),
                ..LabelModification::default()
            },
        )
        .unwrap();
        assert_eq!(home.labels[0].text, "First");
        assert_eq!(home.labels[1].text, "Second");
        assert!(home.labels.iter().all(|label| {
            label.style.as_ref().is_some_and(|style| {
                style.font_size == DEFAULT_PLAN_TEXT_FONT_SIZE
                    && style.alignment == TextAlignment::Left
            }) && label.pitch == Some(0.5)
        }));
        assert_eq!(
            home.selected_item_ids(),
            &ids.into_iter().rev().collect::<Vec<_>>()
        );
    }

    #[test]
    fn source_keys_and_controller_specific_branches_are_pinned() {
        let source_dir = repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller",
        );
        for (file, fragments) in [
            (
                "PolylineController.java",
                &[
                    "\"undoModifyPolylinesName\"",
                    "dashStyle == Polyline.DashStyle.CUSTOMIZED && dashPattern != null",
                    "polyline.getDashStyle() != Polyline.DashStyle.SOLID ? dashOffset : 0",
                    "polyline.setVisibleIn3D(false)",
                    "this.home.setSelectedItems(Arrays.asList(this.oldSelection))",
                ][..],
            ),
            (
                "DimensionLineController.java",
                &[
                    "\"undoModifyDimensionLinesName\"",
                    "dimensionLine.isElevationDimensionLine()",
                    "elevationStart + dimensionLine.getElevationEnd() - dimensionLine.getElevationStart()",
                    "defaultStyle.deriveStyle(lengthFontSize)",
                    "this.home.setSelectedItems(Arrays.asList(this.oldSelection))",
                ][..],
            ),
            (
                "LabelController.java",
                &[
                    "\"undoModifyLabelsName\"",
                    "text.trim().length() == 0",
                    "defaultStyle.deriveStyle(alignment)",
                    "label.setPitch(null)",
                    "this.home.setSelectedItems(Arrays.asList(this.oldSelection))",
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
    fn real_project_annotation_edits_are_memory_only() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.exists() {
            return;
        }
        let before_metadata = std::fs::metadata(path).unwrap();
        let mut result = read_home(File::open(path).unwrap()).unwrap();

        if let Some(polyline) = result.home.polylines.first() {
            let id = polyline.id.clone();
            let value = polyline.thickness + 1.0;
            result.home.set_selected_items(vec![id]);
            let mut history = ContextUndoHistory::new();
            PolylineController::modify_selected(
                &mut result.home,
                &mut history,
                &PolylineModification {
                    thickness: EditValue::Set(value),
                    ..PolylineModification::default()
                },
            )
            .unwrap();
            history.undo(&mut result.home).unwrap();
        }
        if let Some(line) = result.home.dimension_lines.first() {
            let id = line.id.clone();
            let value = line.offset + 1.0;
            result.home.set_selected_items(vec![id]);
            let mut history = ContextUndoHistory::new();
            DimensionLineController::modify_selected(
                &mut result.home,
                &mut history,
                &DimensionLineModification {
                    offset: EditValue::Set(value),
                    ..DimensionLineModification::default()
                },
            )
            .unwrap();
            history.undo(&mut result.home).unwrap();
        }
        if let Some(label) = result.home.labels.first() {
            let id = label.id.clone();
            let value = label.elevation + 1.0;
            result.home.set_selected_items(vec![id]);
            let mut history = ContextUndoHistory::new();
            LabelController::modify_selected(
                &mut result.home,
                &mut history,
                &LabelModification {
                    elevation: EditValue::Set(value),
                    ..LabelModification::default()
                },
            )
            .unwrap();
            history.undo(&mut result.home).unwrap();
        }

        let after_metadata = std::fs::metadata(path).unwrap();
        assert_eq!(before_metadata.len(), after_metadata.len());
        assert_eq!(
            before_metadata.modified().ok(),
            after_metadata.modified().ok()
        );
    }
}
