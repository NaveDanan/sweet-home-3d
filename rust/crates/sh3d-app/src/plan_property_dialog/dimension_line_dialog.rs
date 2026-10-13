//! Java `DimensionLinePanel`: the Modify dimensions dialog.
//!
//! The layout follows `DimensionLinePanel.layoutComponents`: the "Start point"
//! and "End point" panels, the latter also holding the distance between end
//! points, the extension lines and the plan / elevation orientation, followed
//! by the "Style" and "3D rendering" panels. Edits follow
//! `DimensionLineController`: the orientation ties the end point to the start
//! point and the distance moves the end point along the dimension line.

use std::f32::consts::FRAC_PI_2;

use eframe::egui::{self, Vec2};
use sh3d_command::DimensionLineModification;
use sh3d_core::{DimensionLine, Home};

use super::room_dialog::{control_width, nullable_checkbox, separator, text_width};
use super::{DialogAction, MixedValue, mixed, validate_mixed_finite};
use crate::dialog_theme as theme;
use crate::home_furniture_dialog::{
    FurnitureColorDialogState, PickerAction, color32_from_java, show_color_picker,
};
use crate::plan_dialog_localization::{DIMENSION_LINE_PANEL, PlanDialogLocalization};

/// Java's `standardGap` between grid cells.
const GAP: f32 = 5.0;
/// Preferred widths of Java's nullable length spinners, arrows included.
const LENGTH_SPINNER_WIDTH: f32 = 145.0;
const DISTANCE_SPINNER_WIDTH: f32 = 175.0;
const FONT_SIZE_SPINNER_WIDTH: f32 = 80.0;
const COLOR_BUTTON_WIDTH: f32 = 40.0;
/// Left plus right inner margin of [`theme::fieldset`].
const FIELDSET_MARGIN: f32 = 24.0;
/// Java `UserPreferences.getDefaultTextStyle(DimensionLine.class)` size.
const DEFAULT_LENGTH_FONT_SIZE: f32 = 18.0;
/// Java `ColorButton` shows the panel foreground when no color is set.
const DEFAULT_COLOR: u32 = 0xFF_00_00_00;
/// Bounds of Java's font size and offset spinner models, in centimeters.
const MINIMUM_FONT_SIZE: f32 = 5.0;
const MAXIMUM_FONT_SIZE: f32 = 999.0;
const MAXIMUM_OFFSET: f32 = 10_000.0;
/// Java's "Vertical" label orientation radio button sets a -90° pitch.
const VERTICAL_PITCH: f32 = -FRAC_PI_2;
const PITCH_TOLERANCE: f32 = 1E-4;

/// Java `DimensionLineController.DimensionLineOrientation`. Diagonal lines and
/// selections mixing orientations have no orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DimensionLineOrientation {
    Plan,
    Elevation,
}

impl DimensionLineOrientation {
    fn of(line: &DimensionLine) -> Option<Self> {
        if is_elevation_dimension_line(line) {
            Some(Self::Elevation)
        } else if line.elevation_start == line.elevation_end {
            Some(Self::Plan)
        } else {
            None
        }
    }
}

/// Java `DimensionLine.isElevationDimensionLine`.
fn is_elevation_dimension_line(line: &DimensionLine) -> bool {
    line.x_start == line.x_end
        && line.y_start == line.y_end
        && line.elevation_start != line.elevation_end
}

#[derive(Debug, Clone)]
pub struct DimensionLineDialogState {
    pub selection_count: usize,
    pub x_start: MixedValue<f32>,
    pub y_start: MixedValue<f32>,
    pub elevation_start: MixedValue<f32>,
    pub x_end: MixedValue<f32>,
    pub y_end: MixedValue<f32>,
    pub elevation_end: MixedValue<f32>,
    pub offset: MixedValue<f32>,
    pub length_font_size: MixedValue<f32>,
    pub color: MixedValue<u32>,
    pub visible_in_3d: MixedValue<bool>,
    /// Radians, like `DimensionLine.pitch`.
    pub pitch: MixedValue<f32>,
    orientation: Option<DimensionLineOrientation>,
    editable_distance: bool,
    pub error: Option<String>,
    color_dialog: Option<FurnitureColorDialogState>,
    focus_requested: bool,
}

impl DimensionLineDialogState {
    pub fn from_home(home: &Home) -> Option<Self> {
        let selected = home
            .dimension_lines
            .iter()
            .filter(|line| home.selected_item_ids().contains(&line.id))
            .collect::<Vec<_>>();
        let first = *selected.first()?;
        let mut elevation_end = mixed(&selected, |line| line.elevation_end);
        if selected
            .iter()
            .any(|line| is_elevation_dimension_line(line) != is_elevation_dimension_line(first))
        {
            elevation_end.mixed = true;
        }
        let color = match first.color {
            Some(color) if selected.iter().all(|line| line.color == Some(color)) => MixedValue {
                value: color,
                mixed: false,
                edited: false,
            },
            _ => MixedValue {
                value: DEFAULT_COLOR,
                mixed: true,
                edited: false,
            },
        };
        let orientation = DimensionLineOrientation::of(first).filter(|orientation| {
            selected
                .iter()
                .all(|line| DimensionLineOrientation::of(line) == Some(*orientation))
        });
        let mut state = Self {
            selection_count: selected.len(),
            x_start: mixed(&selected, |line| line.x_start),
            y_start: mixed(&selected, |line| line.y_start),
            elevation_start: mixed(&selected, |line| line.elevation_start),
            x_end: mixed(&selected, |line| line.x_end),
            y_end: mixed(&selected, |line| line.y_end),
            elevation_end,
            offset: mixed(&selected, |line| line.offset),
            length_font_size: mixed(&selected, |line| {
                line.length_style
                    .as_ref()
                    .map_or(DEFAULT_LENGTH_FONT_SIZE, |style| style.font_size)
            }),
            color,
            visible_in_3d: mixed(&selected, |line| line.visible_in_3d),
            pitch: mixed(&selected, |line| line.pitch),
            orientation,
            editable_distance: false,
            error: None,
            color_dialog: None,
            focus_requested: false,
        };
        state.editable_distance = state.end_points().is_some();
        Some(state)
    }

    #[must_use]
    pub fn orientation(&self) -> Option<DimensionLineOrientation> {
        self.orientation
    }

    /// Whether the distance row is shown and the orientation can change,
    /// Java `DimensionLineController.isEditableDistance`.
    #[must_use]
    pub fn editable_distance(&self) -> bool {
        self.editable_distance
    }

    /// Start and end points when every coordinate is shared by the selection.
    fn end_points(&self) -> Option<([f32; 3], [f32; 3])> {
        let coordinates = [
            &self.x_start,
            &self.y_start,
            &self.elevation_start,
            &self.x_end,
            &self.y_end,
            &self.elevation_end,
        ];
        if coordinates.iter().any(|value| value.mixed) {
            return None;
        }
        Some((
            [
                self.x_start.value,
                self.y_start.value,
                self.elevation_start.value,
            ],
            [self.x_end.value, self.y_end.value, self.elevation_end.value],
        ))
    }

    /// Java `DimensionLine.getLength` of the edited end points.
    #[must_use]
    pub fn distance_to_end_point(&self) -> Option<f32> {
        let (start, end) = self.end_points()?;
        let delta = glam::Vec3::from(end) - glam::Vec3::from(start);
        Some(delta.length())
    }

    fn visible_in_3d_value(&self) -> Option<bool> {
        (!self.visible_in_3d.mixed).then_some(self.visible_in_3d.value)
    }

    fn pitch_value(&self) -> Option<f32> {
        (!self.pitch.mixed).then_some(self.pitch.value)
    }

    pub fn set_x_start(&mut self, x_start: f32) {
        self.x_start.set(x_start);
        if self.orientation == Some(DimensionLineOrientation::Elevation) {
            self.x_end.set(x_start);
        }
    }

    pub fn set_y_start(&mut self, y_start: f32) {
        self.y_start.set(y_start);
        if self.orientation == Some(DimensionLineOrientation::Elevation) {
            self.y_end.set(y_start);
        }
    }

    /// Moves the end elevation by the same amount, like Java's panel.
    pub fn set_elevation_start(&mut self, elevation_start: f32) {
        if !self.elevation_start.mixed && !self.elevation_end.mixed {
            let end = self.elevation_end.value + elevation_start - self.elevation_start.value;
            self.elevation_end.set(end);
        }
        self.elevation_start.set(elevation_start);
        if self.orientation == Some(DimensionLineOrientation::Plan) {
            self.elevation_end.set(elevation_start);
        }
    }

    pub fn set_x_end(&mut self, x_end: f32) {
        self.x_end.set(x_end);
        if self.orientation == Some(DimensionLineOrientation::Elevation) {
            self.x_start.set(x_end);
        }
    }

    pub fn set_y_end(&mut self, y_end: f32) {
        self.y_end.set(y_end);
        if self.orientation == Some(DimensionLineOrientation::Elevation) {
            self.y_start.set(y_end);
        }
    }

    /// Moves the end point along the dimension line so that it lies at
    /// `distance` from the start point.
    pub fn set_distance_to_end_point(&mut self, distance: f32) {
        let Some((start, end)) = self.end_points() else {
            return;
        };
        let start = glam::DVec3::from(start.map(f64::from));
        let delta = glam::DVec3::from(end.map(f64::from)) - start;
        let length = delta.length();
        let direction = if length > 0.0 {
            delta / length
        } else {
            glam::DVec3::X
        };
        let end = start + direction * f64::from(distance);
        self.x_end.set(end.x as f32);
        self.y_end.set(end.y as f32);
        self.elevation_end.set(end.z as f32);
    }

    pub fn set_orientation(&mut self, orientation: DimensionLineOrientation) {
        if self.orientation == Some(orientation) {
            return;
        }
        let distance = self.distance_to_end_point();
        self.orientation = Some(orientation);
        if orientation == DimensionLineOrientation::Plan
            && let Some(pitch) = self.pitch_value()
            && pitch != 0.0
            && pitch != FRAC_PI_2
        {
            self.pitch.set(0.0);
        }
        if let Some(distance) = distance {
            let (x_start, y_start, elevation_start) = (
                self.x_start.value,
                self.y_start.value,
                self.elevation_start.value,
            );
            match orientation {
                DimensionLineOrientation::Plan => {
                    self.elevation_end.set(elevation_start);
                    self.y_end.set(y_start);
                    self.x_end.set(x_start + distance);
                }
                DimensionLineOrientation::Elevation => {
                    self.x_end.set(x_start);
                    self.y_end.set(y_start);
                    self.elevation_end.set(elevation_start + distance);
                }
            }
        }
    }

    /// Java's orientation radio buttons are enabled with an editable distance.
    fn orientation_enabled(&self) -> bool {
        self.editable_distance
    }

    fn elevation_start_enabled(&self) -> bool {
        self.visible_in_3d_value() == Some(true)
            || self.orientation == Some(DimensionLineOrientation::Elevation)
    }

    fn end_point_enabled(&self) -> bool {
        self.orientation == Some(DimensionLineOrientation::Plan)
    }

    fn pitch_enabled(&self) -> bool {
        self.visible_in_3d_value() == Some(true)
            && self.orientation == Some(DimensionLineOrientation::Plan)
    }

    /// Selected label orientation radio: `Some(false)` for horizontal,
    /// `Some(true)` for vertical.
    fn vertical_pitch(&self) -> Option<bool> {
        if self.orientation == Some(DimensionLineOrientation::Elevation) {
            return None;
        }
        let pitch = self.pitch_value()?;
        if pitch.abs() < PITCH_TOLERANCE {
            Some(false)
        } else if (pitch.abs() - FRAC_PI_2).abs() < PITCH_TOLERANCE {
            Some(true)
        } else {
            None
        }
    }

    pub fn set_vertical_pitch(&mut self, vertical: bool) {
        self.pitch.set(if vertical { VERTICAL_PITCH } else { 0.0 });
    }

    pub fn has_changes(&self) -> bool {
        [
            self.x_start.edited,
            self.y_start.edited,
            self.elevation_start.edited,
            self.x_end.edited,
            self.y_end.edited,
            self.elevation_end.edited,
            self.offset.edited,
            self.length_font_size.edited,
            self.color.edited,
            self.visible_in_3d.edited,
            self.pitch.edited,
        ]
        .into_iter()
        .any(|edited| edited)
    }

    pub fn build_modification(&self) -> Result<DimensionLineModification, String> {
        for (name, value) in [
            ("X start", &self.x_start),
            ("Y start", &self.y_start),
            ("start elevation", &self.elevation_start),
            ("X end", &self.x_end),
            ("Y end", &self.y_end),
            ("end elevation", &self.elevation_end),
            ("extension lines", &self.offset),
            ("pitch", &self.pitch),
        ] {
            validate_mixed_finite(name, value)?;
        }
        if self.length_font_size.edited
            && (!self.length_font_size.value.is_finite() || self.length_font_size.value <= 0.0)
        {
            return Err("Font size must be greater than zero".to_owned());
        }
        Ok(DimensionLineModification {
            x_start: self.x_start.edit_value(),
            y_start: self.y_start.edit_value(),
            elevation_start: self.elevation_start.edit_value(),
            x_end: self.x_end.edit_value(),
            y_end: self.y_end.edit_value(),
            elevation_end: self.elevation_end.edit_value(),
            offset: self.offset.edit_value(),
            length_font_size: self.length_font_size.edit_value(),
            color: self.color.edit_value(),
            visible_in_3d: self.visible_in_3d.edit_value(),
            pitch: self.pitch.edit_value(),
        })
    }

    pub fn show(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> DialogAction {
        let mut action = DialogAction::None;
        let picker_open = self.color_dialog.is_some();
        theme::modal(egui::Id::new("modify_dimension_lines_dialog"))
            .java_style()
            .fit_content_width()
            .show(ctx, |ui| {
                theme::apply(ui);
                let layout = DialogLayout::measure(ui, strings);
                ui.set_width(layout.panel_width() + 20.0);
                if theme::title_bar(
                    ui,
                    strings.text(DIMENSION_LINE_PANEL, "dimensionLineModification.title"),
                ) {
                    action = DialogAction::Cancel;
                }
                egui::Frame::NONE
                    .inner_margin(egui::Margin {
                        left: 10,
                        right: 10,
                        top: 12,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        ui.set_width(layout.panel_width());
                        self.show_start_point(ui, strings, &layout);
                        let focus = self.show_end_point(ui, strings, &layout);
                        if !self.focus_requested {
                            if let Some(response) = focus {
                                focus_and_select_all(ui, &response);
                            }
                            self.focus_requested = true;
                        }
                        self.show_style(ui, strings, &layout);
                        self.show_rendering_3d(ui, strings, &layout);
                        if let Some(error) = self.error.as_deref() {
                            theme::error_label(ui, &strings.validation_message(error));
                        }
                        ui.add_space(12.0);
                        // Java's option pane only offers OK and Cancel.
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let button_width = 72.0;
                            let span = button_width * 2.0 + ui.spacing().item_spacing.x;
                            ui.add_space((ui.available_width() - span).max(0.0));
                            if theme::primary_button_sized(ui, button_width, &strings.ok).clicked()
                            {
                                action = DialogAction::Ok;
                            }
                            if theme::button_sized(ui, button_width, &strings.cancel).clicked() {
                                action = DialogAction::Cancel;
                            }
                        });
                        if !picker_open && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                            action = DialogAction::Ok;
                        }
                    });
            });
        if self.show_color_dialog(ctx, strings) {
            return DialogAction::None;
        }
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            DialogAction::Cancel
        } else {
            action
        }
    }

    fn show_start_point(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        layout: &DialogLayout,
    ) {
        let maximum = strings.maximum_length_cm();
        theme::fieldset(
            ui,
            strings.text(DIMENSION_LINE_PANEL, "startPointPanel.title"),
            |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(0.0, GAP);
                row(ui, |ui| {
                    label_cell(ui, layout.start[0], text(strings, "xLabel.text"), false);
                    if let Some(value) = length_spinner(
                        ui,
                        strings,
                        layout.start[1],
                        &self.x_start,
                        -maximum..=maximum,
                    )
                    .1
                    {
                        self.set_x_start(value);
                    }
                    ui.add_space(2.0 * GAP);
                    label_cell(
                        ui,
                        layout.start[2] - 2.0 * GAP,
                        text(strings, "yLabel.text"),
                        false,
                    );
                    if let Some(value) = length_spinner(
                        ui,
                        strings,
                        layout.start[3],
                        &self.y_start,
                        -maximum..=maximum,
                    )
                    .1
                    {
                        self.set_y_start(value);
                    }
                });
                row(ui, |ui| {
                    label_cell(
                        ui,
                        layout.start[0],
                        text(strings, "elevationLabel.text"),
                        false,
                    );
                    let enabled = self.elevation_start_enabled();
                    let changed = ui
                        .add_enabled_ui(enabled, |ui| {
                            length_spinner(
                                ui,
                                strings,
                                layout.start[1],
                                &self.elevation_start,
                                0.0..=maximum,
                            )
                            .1
                        })
                        .inner;
                    if let Some(value) = changed {
                        self.set_elevation_start(value);
                    }
                });
            },
        );
        ui.add_space(GAP);
    }

    /// Returns the distance spinner, or the extension lines spinner when the
    /// distance is hidden: Java's initially focused field.
    fn show_end_point(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        layout: &DialogLayout,
    ) -> Option<egui::Response> {
        let maximum = strings.maximum_length_cm();
        let [c0, c1, c2, c3] = layout.end;
        let mut focus = None;
        theme::fieldset(
            ui,
            strings.text(DIMENSION_LINE_PANEL, "endPointPanel.title"),
            |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(0.0, GAP);
                let enabled = self.end_point_enabled();
                row(ui, |ui| {
                    label_cell(ui, c0, text(strings, "xLabel.text"), false);
                    let changed = ui
                        .add_enabled_ui(enabled, |ui| {
                            length_spinner(ui, strings, c1, &self.x_end, -maximum..=maximum).1
                        })
                        .inner;
                    if let Some(value) = changed {
                        self.set_x_end(value);
                    }
                    label_cell(ui, c2 - GAP, text(strings, "yLabel.text"), true);
                    ui.add_space(GAP);
                    let changed = ui
                        .add_enabled_ui(enabled, |ui| {
                            length_spinner(ui, strings, c3, &self.y_end, -maximum..=maximum).1
                        })
                        .inner;
                    if let Some(value) = changed {
                        self.set_y_end(value);
                    }
                });
                if self.editable_distance {
                    row(ui, |ui| {
                        label_cell(
                            ui,
                            c0 + c1 + c2 - GAP,
                            text(strings, "distanceToEndPointLabel.text"),
                            true,
                        );
                        ui.add_space(GAP);
                        let distance = MixedValue {
                            value: self.distance_to_end_point().unwrap_or_default(),
                            mixed: false,
                            edited: false,
                        };
                        let minimum = strings.minimum_length_cm();
                        let (response, changed) = length_spinner(
                            ui,
                            strings,
                            c3,
                            &distance,
                            minimum..=2.0 * maximum * std::f32::consts::SQRT_2,
                        );
                        if let Some(value) = changed {
                            self.set_distance_to_end_point(value);
                        }
                        focus = Some(response);
                    });
                }
                row(ui, |ui| {
                    ui.add_space(c0 + c1);
                    label_cell(ui, c2, text(strings, "offsetLabel.text"), false);
                    let (response, changed) = length_spinner(
                        ui,
                        strings,
                        c3,
                        &self.offset,
                        -MAXIMUM_OFFSET..=MAXIMUM_OFFSET,
                    );
                    if let Some(value) = changed {
                        self.offset.set(value);
                    }
                    if focus.is_none() {
                        focus = Some(response);
                    }
                });
                separator(ui);
                ui.add_enabled_ui(self.orientation_enabled(), |ui| {
                    row(ui, |ui| {
                        for (orientation, width, inset, key) in [
                            (
                                DimensionLineOrientation::Plan,
                                c0 + c1,
                                0.0,
                                "planDimensionLineRadioButton.text",
                            ),
                            (
                                DimensionLineOrientation::Elevation,
                                c2 + c3,
                                2.0 * GAP,
                                "elevationDimensionLineRadioButton.text",
                            ),
                        ] {
                            let label = text(strings, key);
                            let free = (width - inset - control_width(ui, label)).max(0.0);
                            ui.add_space(inset + free / 2.0);
                            if theme::radio(ui, self.orientation == Some(orientation), label)
                                .clicked()
                            {
                                self.set_orientation(orientation);
                            }
                            ui.add_space(free / 2.0);
                        }
                    });
                });
            },
        );
        ui.add_space(GAP);
        focus
    }

    fn show_style(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        layout: &DialogLayout,
    ) {
        let mut open_color = false;
        theme::fieldset(
            ui,
            strings.text(DIMENSION_LINE_PANEL, "stylePanel.title"),
            |ui| {
                row(ui, |ui| {
                    // Java's style panel cells have no weight, so the row is
                    // centered in the panel.
                    ui.add_space(((layout.inner_width - layout.style_width) / 2.0).max(0.0));
                    let font_label = text(strings, "lengthFontSizeLabel.text");
                    label_cell(ui, text_width(ui, font_label) + GAP, font_label, false);
                    if let Some(value) = length_spinner(
                        ui,
                        strings,
                        FONT_SIZE_SPINNER_WIDTH,
                        &self.length_font_size,
                        MINIMUM_FONT_SIZE..=MAXIMUM_FONT_SIZE,
                    )
                    .1
                    {
                        self.length_font_size.set(value);
                    }
                    ui.add_space(2.0 * GAP);
                    let color_label = text(strings, "colorLabel.text");
                    label_cell(ui, text_width(ui, color_label) + GAP, color_label, false);
                    open_color = theme::color_preview_sized(
                        ui,
                        COLOR_BUTTON_WIDTH,
                        color32_from_java(self.color.value),
                        Vec2::new(26.0, 12.0),
                    )
                    .clicked();
                });
            },
        );
        if open_color {
            self.color_dialog = Some(FurnitureColorDialogState::new(self.color.value));
        }
    }

    fn show_rendering_3d(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        layout: &DialogLayout,
    ) {
        theme::fieldset(
            ui,
            strings.text(DIMENSION_LINE_PANEL, "rendering3DPanel.title"),
            |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(0.0, GAP);
                let indent = ((layout.inner_width - layout.rendering_width) / 2.0).max(0.0);
                row(ui, |ui| {
                    ui.add_space(indent);
                    nullable_checkbox(
                        ui,
                        &mut self.visible_in_3d,
                        text(strings, "visibleIn3DViewCheckBox.text"),
                    );
                });
                row(ui, |ui| {
                    ui.add_space(indent);
                    let pitch_label = text(strings, "pitchLabel.text");
                    label_cell(ui, text_width(ui, pitch_label) + GAP, pitch_label, false);
                    let vertical = self.vertical_pitch();
                    ui.add_enabled_ui(self.pitch_enabled(), |ui| {
                        ui.spacing_mut().item_spacing.x = GAP;
                        if theme::radio(
                            ui,
                            vertical == Some(false),
                            text(strings, "pitch0DegreeRadioButton.text"),
                        )
                        .clicked()
                        {
                            self.set_vertical_pitch(false);
                        }
                        if theme::radio(
                            ui,
                            vertical == Some(true),
                            text(strings, "pitch90DegreeRadioButton.text"),
                        )
                        .clicked()
                        {
                            self.set_vertical_pitch(true);
                        }
                    });
                });
            },
        );
    }

    fn show_color_dialog(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> bool {
        let Some(mut dialog) = self.color_dialog.take() else {
            return false;
        };
        match show_color_picker(
            ctx,
            "dimension_line_color_dialog",
            strings.text(DIMENSION_LINE_PANEL, "colorDialog.title"),
            &mut dialog,
            strings,
        ) {
            PickerAction::Ok => self.color.set(dialog.color()),
            PickerAction::Cancel => {}
            PickerAction::None => self.color_dialog = Some(dialog),
        }
        true
    }
}

/// Cell widths derived from the localized labels, like the preferred sizes
/// Java's `GridBagLayout` computes, with the extra width of the widest panel
/// shared by the spinner columns.
struct DialogLayout {
    /// Content width of every panel.
    inner_width: f32,
    /// Columns of the start point grid.
    start: [f32; 4],
    /// Columns of the end point grid.
    end: [f32; 4],
    style_width: f32,
    rendering_width: f32,
}

impl DialogLayout {
    fn measure(ui: &egui::Ui, strings: &PlanDialogLocalization) -> Self {
        let width = |key: &str| text_width(ui, text(strings, key));
        let control = |key: &str| control_width(ui, text(strings, key));
        let x = width("xLabel.text");
        let y = width("yLabel.text");

        let start_label = x.max(width("elevationLabel.text")) + GAP;
        // The Y label has a double gap on its left and a gap on its right.
        let start_y_label = y + 3.0 * GAP;
        let start_width = start_label + LENGTH_SPINNER_WIDTH + start_y_label + LENGTH_SPINNER_WIDTH;

        let end_label = x + GAP;
        let end_right_label = (y + 3.0 * GAP).max(width("offsetLabel.text") + GAP);
        let distance_label = width("distanceToEndPointLabel.text") + GAP;
        let end_width =
            (end_label + LENGTH_SPINNER_WIDTH + end_right_label + DISTANCE_SPINNER_WIDTH)
                .max(distance_label + DISTANCE_SPINNER_WIDTH)
                .max(
                    control("planDimensionLineRadioButton.text")
                        + 2.0 * GAP
                        + control("elevationDimensionLineRadioButton.text"),
                );

        let style_width = width("lengthFontSizeLabel.text")
            + GAP
            + FONT_SIZE_SPINNER_WIDTH
            + 2.0 * GAP
            + width("colorLabel.text")
            + GAP
            + COLOR_BUTTON_WIDTH;
        let rendering_width = control("visibleIn3DViewCheckBox.text").max(
            width("pitchLabel.text")
                + GAP
                + control("pitch0DegreeRadioButton.text")
                + GAP
                + control("pitch90DegreeRadioButton.text"),
        );

        let inner_width = start_width
            .max(end_width)
            .max(style_width)
            .max(rendering_width)
            .ceil();

        let start_spinner = LENGTH_SPINNER_WIDTH + (inner_width - start_width) / 2.0;
        let end_extra = (inner_width
            - (end_label + LENGTH_SPINNER_WIDTH + end_right_label + DISTANCE_SPINNER_WIDTH))
            / 2.0;
        // Keep room for the distance label, which spans the first three columns.
        let end_right_spinner = (DISTANCE_SPINNER_WIDTH + end_extra)
            .min(inner_width - distance_label)
            .max(DISTANCE_SPINNER_WIDTH);
        let end_x_spinner = inner_width - end_label - end_right_label - end_right_spinner;
        Self {
            inner_width,
            start: [start_label, start_spinner, start_y_label, start_spinner],
            end: [end_label, end_x_spinner, end_right_label, end_right_spinner],
            style_width,
            rendering_width,
        }
    }

    fn panel_width(&self) -> f32 {
        self.inner_width + FIELDSET_MARGIN
    }
}

fn text<'a>(strings: &'a PlanDialogLocalization, key: &str) -> &'a str {
    strings.text(DIMENSION_LINE_PANEL, key)
}

/// One grid row whose cells are placed side by side without spacing.
fn row<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        add(ui)
    })
    .inner
}

/// A label filling a grid cell of `width`, aligned to its start or its end.
fn label_cell(ui: &mut egui::Ui, width: f32, label: &str, align_end: bool) {
    let padding = (width - text_width(ui, label)).max(0.0);
    if align_end {
        ui.add_space(padding);
    }
    theme::single_line_label(ui, label);
    if !align_end {
        ui.add_space(padding);
    }
}

/// A nullable length spinner displaying `value` in the preferred unit.
/// Returns its text field and the new length in centimeters once edited.
fn length_spinner(
    ui: &mut egui::Ui,
    strings: &PlanDialogLocalization,
    width: f32,
    value: &MixedValue<f32>,
    range_cm: std::ops::RangeInclusive<f32>,
) -> (egui::Response, Option<f32>) {
    let mut display = strings.centimeter_to_unit(value.value);
    let response = theme::spinner_decimals_with_precision(
        ui,
        width,
        &mut display,
        strings.centimeter_to_unit(*range_cm.start())..=strings.centimeter_to_unit(*range_cm.end()),
        strings.length_step(),
        strings.length_min_decimals(),
        Some(strings.length_max_decimals()),
        value.mixed,
    );
    let changed = response
        .changed()
        .then(|| strings.unit_to_centimeter(display));
    (response, changed)
}

/// Java `SwingTools.showConfirmDialog` focuses a spinner with its text selected.
fn focus_and_select_all(ui: &egui::Ui, response: &egui::Response) {
    response.request_focus();
    let length = ui
        .data(|data| data.get_temp::<String>(response.id))
        .map_or(0, |text| text.chars().count());
    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), response.id) {
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(length),
            )));
        state.store(ui.ctx(), response.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_command::EditValue;
    use sh3d_core::ObjectId;

    fn line(id: &str, start: (f32, f32, f32), end: (f32, f32, f32)) -> DimensionLine {
        DimensionLine {
            id: ObjectId::from(id),
            properties: Default::default(),
            x_start: start.0,
            y_start: start.1,
            elevation_start: start.2,
            x_end: end.0,
            y_end: end.1,
            elevation_end: end.2,
            offset: 20.0,
            end_mark_size: 10.0,
            pitch: 0.0,
            length_style: None,
            color: None,
            visible_in_3d: false,
            level_id: None,
        }
    }

    fn state(lines: Vec<DimensionLine>) -> DimensionLineDialogState {
        let mut home = Home::default();
        let ids = lines.iter().map(|line| line.id.clone()).collect();
        home.dimension_lines = lines;
        home.set_selected_items(ids);
        DimensionLineDialogState::from_home(&home).unwrap()
    }

    #[test]
    fn plan_line_exposes_distance_and_plan_orientation() {
        let state = state(vec![line("a", (0.0, 0.0, 0.0), (300.0, 400.0, 0.0))]);
        assert_eq!(state.orientation(), Some(DimensionLineOrientation::Plan));
        assert!(state.editable_distance());
        assert_eq!(state.distance_to_end_point(), Some(500.0));
        assert!(state.end_point_enabled());
        assert!(!state.elevation_start_enabled());
        assert!(!state.pitch_enabled());
        assert!(!state.has_changes());
    }

    #[test]
    fn distance_moves_end_point_along_the_line() {
        let mut state = state(vec![line("a", (100.0, 0.0, 0.0), (0.0, 0.0, 0.0))]);
        state.set_distance_to_end_point(40.0);
        assert_eq!(state.x_end.value, 60.0);
        assert_eq!(state.y_end.value, 0.0);
        assert_eq!(state.elevation_end.value, 0.0);
        let modification = state.build_modification().unwrap();
        assert_eq!(modification.x_end, EditValue::Set(60.0));
        assert_eq!(modification.x_start, EditValue::Keep);
    }

    #[test]
    fn elevation_orientation_raises_end_point_above_start_point() {
        let mut state = state(vec![line("a", (10.0, 20.0, 0.0), (110.0, 20.0, 0.0))]);
        state.set_orientation(DimensionLineOrientation::Elevation);
        assert_eq!(
            (
                state.x_end.value,
                state.y_end.value,
                state.elevation_end.value
            ),
            (10.0, 20.0, 100.0)
        );
        assert!(!state.end_point_enabled());
        assert!(state.elevation_start_enabled());
        state.set_x_start(50.0);
        assert_eq!(state.x_end.value, 50.0);
        state.set_elevation_start(30.0);
        assert_eq!(state.elevation_end.value, 130.0);

        state.set_orientation(DimensionLineOrientation::Plan);
        assert_eq!(
            (
                state.x_end.value,
                state.y_end.value,
                state.elevation_end.value
            ),
            (150.0, 20.0, 30.0)
        );
    }

    #[test]
    fn elevation_line_is_detected_and_keeps_its_height_when_moved() {
        let state_lines = vec![line("a", (10.0, 20.0, 0.0), (10.0, 20.0, 250.0))];
        let mut state = state(state_lines);
        assert_eq!(
            state.orientation(),
            Some(DimensionLineOrientation::Elevation)
        );
        assert_eq!(state.distance_to_end_point(), Some(250.0));
        state.set_distance_to_end_point(100.0);
        assert_eq!(
            (
                state.x_end.value,
                state.y_end.value,
                state.elevation_end.value
            ),
            (10.0, 20.0, 100.0)
        );
    }

    #[test]
    fn mixed_selection_hides_distance_and_disables_orientation() {
        let state = state(vec![
            line("a", (0.0, 0.0, 0.0), (100.0, 0.0, 0.0)),
            line("b", (0.0, 50.0, 0.0), (100.0, 50.0, 0.0)),
        ]);
        assert!(state.y_start.mixed);
        assert!(!state.editable_distance());
        assert!(!state.orientation_enabled());
        assert_eq!(state.distance_to_end_point(), None);
        assert_eq!(state.orientation(), Some(DimensionLineOrientation::Plan));
    }

    #[test]
    fn vertical_label_orientation_uses_java_pitch() {
        let mut state = state(vec![line("a", (0.0, 0.0, 0.0), (100.0, 0.0, 0.0))]);
        state.visible_in_3d.set(true);
        assert!(state.pitch_enabled());
        assert_eq!(state.vertical_pitch(), Some(false));
        state.set_vertical_pitch(true);
        assert_eq!(state.vertical_pitch(), Some(true));
        assert_eq!(
            state.build_modification().unwrap().pitch,
            EditValue::Set(-FRAC_PI_2)
        );
    }

    #[test]
    fn unset_or_mixed_colors_show_the_default_color() {
        let mut colored = line("a", (0.0, 0.0, 0.0), (100.0, 0.0, 0.0));
        colored.color = Some(0xFF_12_34_56);
        let plain = line("b", (0.0, 0.0, 0.0), (100.0, 0.0, 0.0));
        let state = state(vec![colored, plain]);
        assert!(state.color.mixed);
        assert_eq!(state.color.value, DEFAULT_COLOR);
        assert_eq!(state.build_modification().unwrap().color, EditValue::Keep);
    }
}
