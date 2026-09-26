//! UI-neutral snapshots and egui dialogs for plan and 3D property actions.
//!
//! Java controllers represent unlike values in a multiple selection with
//! nullable properties. `MixedValue` keeps that distinction explicit: an
//! untouched mixed control produces `EditValue::Keep`, while the first user
//! edit produces `EditValue::Set`.

use eframe::egui::{self, Align, Color32, Layout, Vec2};
use sh3d_command::{
    CompassModification, DimensionLineModification, EditValue, Home3DAttributesModification,
    LabelModification, PolylineModification, RoomModification, SurfacePaint, WallModification,
};
use sh3d_core::{
    Baseboard, Home, HomeTexture, PolylineArrowStyle, PolylineCapStyle, PolylineDashStyle,
    PolylineJoinStyle, TextAlignment, TextStyle,
};

use crate::dialog_theme as theme;
use crate::plan_dialog_localization::{
    BASEBOARD_CHOICE, COMPASS_PANEL, DIMENSION_LINE_PANEL, HOME_3D_ATTRIBUTES_PANEL, LABEL_PANEL,
    POLYLINE_PANEL, PlanDialogLocalization, ROOM_PANEL, TEXTURE_CHOICE, WALL_PANEL,
};

#[derive(Debug, Clone, PartialEq)]
pub struct MixedValue<T> {
    pub value: T,
    pub mixed: bool,
    pub edited: bool,
}

impl<T> MixedValue<T> {
    pub fn set(&mut self, value: T) {
        self.value = value;
        self.mixed = false;
        self.edited = true;
    }

    pub fn edit_value(&self) -> EditValue<T>
    where
        T: Clone,
    {
        if self.edited {
            EditValue::Set(self.value.clone())
        } else {
            EditValue::Keep
        }
    }
}

impl<T> MixedValue<T>
where
    T: Clone + Default + PartialEq,
{
    fn from_values(mut values: impl Iterator<Item = T>) -> Option<Self> {
        let first = values.next()?;
        let mixed = values.any(|value| value != first);
        Some(Self {
            value: if mixed { T::default() } else { first },
            mixed,
            edited: false,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DialogAction {
    #[default]
    None,
    Apply,
    Ok,
    Cancel,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PaintChoice {
    Default,
    #[default]
    Color,
    Texture,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct PaintSnapshot {
    choice: PaintChoice,
    color: u32,
    texture: Option<HomeTexture>,
}

impl PaintSnapshot {
    fn wall(color: Option<u32>, texture: Option<&HomeTexture>) -> Self {
        match (color, texture) {
            (_, Some(texture)) => Self {
                choice: PaintChoice::Texture,
                texture: Some(texture.clone()),
                ..Self::default()
            },
            (Some(color), None) => Self {
                choice: PaintChoice::Color,
                color,
                texture: None,
            },
            (None, None) => Self::default(),
        }
    }

    fn environment(color: u32, texture: Option<&HomeTexture>) -> Self {
        texture.map_or(
            Self {
                choice: PaintChoice::Color,
                color,
                texture: None,
            },
            |texture| Self {
                choice: PaintChoice::Texture,
                color,
                texture: Some(texture.clone()),
            },
        )
    }

    fn surface_paint(&self) -> Result<SurfacePaint, String> {
        match self.choice {
            PaintChoice::Default => Ok(SurfacePaint::Default),
            PaintChoice::Color => Ok(SurfacePaint::Colored(Some(self.color))),
            PaintChoice::Texture => self
                .texture
                .clone()
                .map(SurfacePaint::Textured)
                .ok_or_else(|| "Choose a texture before applying".to_owned()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompassDialogState {
    original: sh3d_core::Compass,
    pub x: f32,
    pub y: f32,
    pub diameter: f32,
    pub visible: bool,
    pub north_direction_degrees: f32,
    pub latitude_degrees: f32,
    pub longitude_degrees: f32,
    pub time_zone: String,
    pub error: Option<String>,
    focus_requested: bool,
}

impl CompassDialogState {
    pub fn from_home(home: &Home) -> Self {
        let compass = &home.compass;
        Self {
            original: compass.clone(),
            x: compass.x,
            y: compass.y,
            diameter: compass.diameter,
            visible: compass.visible,
            north_direction_degrees: compass.north_direction.to_degrees(),
            latitude_degrees: compass.latitude.to_degrees(),
            longitude_degrees: compass.longitude.to_degrees(),
            time_zone: compass.time_zone.clone().unwrap_or_else(platform_time_zone),
            error: None,
            focus_requested: false,
        }
    }

    pub fn has_changes(&self) -> bool {
        let modification = self.modification();
        modification.x != EditValue::Keep
            || modification.y != EditValue::Keep
            || modification.diameter != EditValue::Keep
            || modification.visible != EditValue::Keep
            || modification.north_direction_in_degrees != EditValue::Keep
            || modification.latitude_in_degrees != EditValue::Keep
            || modification.longitude_in_degrees != EditValue::Keep
            || modification.time_zone != EditValue::Keep
    }

    pub fn modification(&self) -> CompassModification {
        CompassModification {
            x: changed(self.original.x, self.x),
            y: changed(self.original.y, self.y),
            diameter: changed(self.original.diameter, self.diameter),
            visible: changed(self.original.visible, self.visible),
            north_direction_in_degrees: changed(
                self.original.north_direction.to_degrees(),
                self.north_direction_degrees,
            ),
            latitude_in_degrees: changed(
                self.original.latitude.to_degrees(),
                self.latitude_degrees,
            ),
            longitude_in_degrees: changed(
                self.original.longitude.to_degrees(),
                self.longitude_degrees,
            ),
            time_zone: changed(
                self.original
                    .time_zone
                    .clone()
                    .unwrap_or_else(platform_time_zone),
                self.time_zone.clone(),
            ),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("X", self.x),
            ("Y", self.y),
            ("diameter", self.diameter),
            ("north direction", self.north_direction_degrees),
            ("latitude", self.latitude_degrees),
            ("longitude", self.longitude_degrees),
        ] {
            if !value.is_finite() {
                return Err(format!("{name} must be a finite number"));
            }
        }
        if self.diameter <= 0.0 {
            return Err("Diameter must be greater than zero".to_owned());
        }
        if !(-90.0..=90.0).contains(&self.latitude_degrees) {
            return Err("Latitude must be between -90° and 90°".to_owned());
        }
        if !(-180.0..=180.0).contains(&self.longitude_degrees) {
            return Err("Longitude must be between -180° and 180°".to_owned());
        }
        if self.time_zone.trim().is_empty() {
            return Err("Time zone is required".to_owned());
        }
        Ok(())
    }

    pub fn show(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> DialogAction {
        let mut action = DialogAction::None;
        theme::modal(egui::Id::new("modify_compass_dialog")).show(ctx, |ui| {
            theme::apply(ui);
            ui.set_width(470.0);
            if theme::title_bar(ui, strings.text(COMPASS_PANEL, "compass.title")) {
                action = DialogAction::Cancel;
            }
            theme::fieldset(
                ui,
                strings.text(COMPASS_PANEL, "compassRosePanel.title"),
                |ui| {
                    egui::Grid::new("compass_rose_grid")
                        .num_columns(2)
                        .spacing(Vec2::new(10.0, 5.0))
                        .show(ui, |ui| {
                            let response = drag_row(
                                ui,
                                strings.text(COMPASS_PANEL, "xLabel.text"),
                                &mut self.x,
                                -100_000.0..=100_000.0,
                            );
                            if !self.focus_requested {
                                response.request_focus();
                                self.focus_requested = true;
                            }
                            drag_row(
                                ui,
                                strings.text(COMPASS_PANEL, "yLabel.text"),
                                &mut self.y,
                                -100_000.0..=100_000.0,
                            );
                            drag_row(
                                ui,
                                strings.text(COMPASS_PANEL, "diameterLabel.text"),
                                &mut self.diameter,
                                0.01..=100_000.0,
                            );
                            drag_row(
                                ui,
                                strings.text(COMPASS_PANEL, "northDirectionLabel.text"),
                                &mut self.north_direction_degrees,
                                -360.0..=360.0,
                            );
                        });
                    theme::checkbox(
                        ui,
                        &mut self.visible,
                        strings.text(COMPASS_PANEL, "visibleCheckBox.text"),
                    );
                },
            );
            theme::fieldset(
                ui,
                strings.text(COMPASS_PANEL, "geographicLocationPanel.title"),
                |ui| {
                    egui::Grid::new("compass_location_grid")
                        .num_columns(2)
                        .spacing(Vec2::new(10.0, 5.0))
                        .show(ui, |ui| {
                            drag_row(
                                ui,
                                strings.text(COMPASS_PANEL, "latitudeLabel.text"),
                                &mut self.latitude_degrees,
                                -90.0..=90.0,
                            );
                            drag_row(
                                ui,
                                strings.text(COMPASS_PANEL, "longitudeLabel.text"),
                                &mut self.longitude_degrees,
                                -180.0..=180.0,
                            );
                            ui.label(strings.text(COMPASS_PANEL, "timeZoneLabel.text"));
                            ui.text_edit_singleline(&mut self.time_zone);
                            ui.end_row();
                        });
                },
            );
            dialog_footer(ui, strings, self.has_changes(), &self.error, &mut action);
        });
        escape_action(ctx, action)
    }
}

#[derive(Debug, Clone)]
pub struct WallDialogState {
    pub selection_count: usize,
    pub x_start: MixedValue<f32>,
    pub y_start: MixedValue<f32>,
    pub x_end: MixedValue<f32>,
    pub y_end: MixedValue<f32>,
    pub thickness: MixedValue<f32>,
    pub height: MixedValue<Option<f32>>,
    pub height_at_end: MixedValue<Option<f32>>,
    pub arc_extent_degrees: MixedValue<Option<f32>>,
    left_paint: MixedValue<PaintSnapshot>,
    right_paint: MixedValue<PaintSnapshot>,
    pub left_shiny: MixedValue<bool>,
    pub right_shiny: MixedValue<bool>,
    pub left_baseboard: MixedValue<Option<Baseboard>>,
    pub right_baseboard: MixedValue<Option<Baseboard>>,
    pub symmetric: MixedValue<bool>,
    pub pattern: MixedValue<Option<String>>,
    pub top_color: MixedValue<Option<u32>>,
    pub available_textures: Vec<HomeTexture>,
    pub error: Option<String>,
    focus_requested: bool,
}

impl WallDialogState {
    pub fn from_home(home: &Home) -> Option<Self> {
        let selected = home
            .walls
            .iter()
            .filter(|wall| home.selected_item_ids().contains(&wall.id))
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return None;
        }
        let available_textures = collect_home_textures(home);
        Some(Self {
            selection_count: selected.len(),
            x_start: mixed(&selected, |wall| wall.x_start),
            y_start: mixed(&selected, |wall| wall.y_start),
            x_end: mixed(&selected, |wall| wall.x_end),
            y_end: mixed(&selected, |wall| wall.y_end),
            thickness: mixed(&selected, |wall| wall.thickness),
            height: mixed(&selected, |wall| wall.height),
            height_at_end: mixed(&selected, |wall| wall.height_at_end),
            arc_extent_degrees: MixedValue::from_values(
                selected
                    .iter()
                    .map(|wall| wall.arc_extent.map(f32::to_degrees)),
            )
            .expect("selected walls"),
            left_paint: MixedValue::from_values(selected.iter().map(|wall| {
                PaintSnapshot::wall(wall.left_side_color, wall.left_side_texture.as_ref())
            }))
            .expect("selected walls"),
            right_paint: MixedValue::from_values(selected.iter().map(|wall| {
                PaintSnapshot::wall(wall.right_side_color, wall.right_side_texture.as_ref())
            }))
            .expect("selected walls"),
            left_shiny: mixed(&selected, |wall| wall.left_side_shininess != 0.0),
            right_shiny: mixed(&selected, |wall| wall.right_side_shininess != 0.0),
            left_baseboard: mixed(&selected, |wall| wall.left_side_baseboard.clone()),
            right_baseboard: mixed(&selected, |wall| wall.right_side_baseboard.clone()),
            symmetric: mixed(&selected, |wall| wall.symmetric),
            pattern: mixed(&selected, |wall| wall.pattern.clone()),
            top_color: mixed(&selected, |wall| wall.top_color),
            available_textures,
            error: None,
            focus_requested: false,
        })
    }

    pub fn has_changes(&self) -> bool {
        [
            self.x_start.edited,
            self.y_start.edited,
            self.x_end.edited,
            self.y_end.edited,
            self.thickness.edited,
            self.height.edited,
            self.height_at_end.edited,
            self.arc_extent_degrees.edited,
            self.left_paint.edited,
            self.right_paint.edited,
            self.left_shiny.edited,
            self.right_shiny.edited,
            self.left_baseboard.edited,
            self.right_baseboard.edited,
            self.symmetric.edited,
            self.pattern.edited,
            self.top_color.edited,
        ]
        .into_iter()
        .any(|edited| edited)
    }

    pub fn build_modification(&self) -> Result<WallModification, String> {
        let paint = |value: &MixedValue<PaintSnapshot>| {
            if value.edited {
                value.value.surface_paint().map(EditValue::Set)
            } else {
                Ok(EditValue::Keep)
            }
        };
        Ok(WallModification {
            x_start: self.x_start.edit_value(),
            y_start: self.y_start.edit_value(),
            x_end: self.x_end.edit_value(),
            y_end: self.y_end.edit_value(),
            thickness: self.thickness.edit_value(),
            height: self.height.edit_value(),
            height_at_end: self.height_at_end.edit_value(),
            arc_extent: map_mixed_option_degrees(&self.arc_extent_degrees),
            left_side_paint: paint(&self.left_paint)?,
            left_side_shininess: map_mixed(&self.left_shiny, |shiny| if shiny { 0.5 } else { 0.0 }),
            left_side_baseboard: self.left_baseboard.edit_value(),
            right_side_paint: paint(&self.right_paint)?,
            right_side_shininess: map_mixed(
                &self.right_shiny,
                |shiny| if shiny { 0.5 } else { 0.0 },
            ),
            right_side_baseboard: self.right_baseboard.edit_value(),
            symmetric: self.symmetric.edit_value(),
            pattern: self.pattern.edit_value(),
            top_color: self.top_color.edit_value(),
            level_id: EditValue::Keep,
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_mixed_finite("X start", &self.x_start)?;
        validate_mixed_finite("Y start", &self.y_start)?;
        validate_mixed_finite("X end", &self.x_end)?;
        validate_mixed_finite("Y end", &self.y_end)?;
        if self.thickness.edited
            && (!self.thickness.value.is_finite() || self.thickness.value <= 0.0)
        {
            return Err("Thickness must be greater than zero".to_owned());
        }
        for (name, value) in [
            ("height", &self.height),
            ("height at end", &self.height_at_end),
        ] {
            if value.edited
                && value
                    .value
                    .is_some_and(|value| !value.is_finite() || value <= 0.0)
            {
                return Err(format!("{name} must be greater than zero"));
            }
        }
        Ok(())
    }

    pub fn show(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> DialogAction {
        let mut action = DialogAction::None;
        theme::modal(egui::Id::new("modify_walls_dialog")).show(ctx, |ui| {
            theme::apply(ui);
            ui.set_width(680.0);
            if theme::title_bar(ui, strings.text(WALL_PANEL, "wall.title")) {
                action = DialogAction::Cancel;
            }
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 150.0).clamp(220.0, 650.0))
                .show(ui, |ui| {
                    ui.columns(2, |columns| {
                        theme::fieldset(
                            &mut columns[0],
                            strings.text(WALL_PANEL, "startPointPanel.title"),
                            |ui| {
                                let response = mixed_drag(
                                    ui,
                                    strings.text(WALL_PANEL, "xLabel.text"),
                                    &mut self.x_start,
                                    -100_000.0..=100_000.0,
                                );
                                if !self.focus_requested {
                                    response.request_focus();
                                    self.focus_requested = true;
                                }
                                mixed_drag(
                                    ui,
                                    strings.text(WALL_PANEL, "yLabel.text"),
                                    &mut self.y_start,
                                    -100_000.0..=100_000.0,
                                );
                            },
                        );
                        theme::fieldset(
                            &mut columns[1],
                            strings.text(WALL_PANEL, "endPointPanel.title"),
                            |ui| {
                                mixed_drag(
                                    ui,
                                    strings.text(WALL_PANEL, "xLabel.text"),
                                    &mut self.x_end,
                                    -100_000.0..=100_000.0,
                                );
                                mixed_drag(
                                    ui,
                                    strings.text(WALL_PANEL, "yLabel.text"),
                                    &mut self.y_end,
                                    -100_000.0..=100_000.0,
                                );
                            },
                        );
                    });
                    ui.columns(2, |columns| {
                        paint_editor(
                            &mut columns[0],
                            strings.text(WALL_PANEL, "leftSidePanel.title"),
                            &mut self.left_paint,
                            &mut self.left_shiny,
                            &self.available_textures,
                            strings,
                            PaintLabels {
                                color: strings.text(WALL_PANEL, "leftSideColorRadioButton.text"),
                                texture: strings
                                    .text(WALL_PANEL, "leftSideTextureRadioButton.text"),
                                matt: strings.text(WALL_PANEL, "leftSideMattRadioButton.text"),
                                shiny: strings.text(WALL_PANEL, "leftSideShinyRadioButton.text"),
                            },
                        );
                        paint_editor(
                            &mut columns[1],
                            strings.text(WALL_PANEL, "rightSidePanel.title"),
                            &mut self.right_paint,
                            &mut self.right_shiny,
                            &self.available_textures,
                            strings,
                            PaintLabels {
                                color: strings.text(WALL_PANEL, "rightSideColorRadioButton.text"),
                                texture: strings
                                    .text(WALL_PANEL, "rightSideTextureRadioButton.text"),
                                matt: strings.text(WALL_PANEL, "rightSideMattRadioButton.text"),
                                shiny: strings.text(WALL_PANEL, "rightSideShinyRadioButton.text"),
                            },
                        );
                    });
                    ui.columns(2, |columns| {
                        baseboard_editor(
                            &mut columns[0],
                            strings.text(WALL_PANEL, "leftSideBaseboardDialog.title"),
                            &mut self.left_baseboard,
                            strings,
                        );
                        baseboard_editor(
                            &mut columns[1],
                            strings.text(WALL_PANEL, "rightSideBaseboardDialog.title"),
                            &mut self.right_baseboard,
                            strings,
                        );
                    });
                    ui.columns(2, |columns| {
                        theme::fieldset(
                            &mut columns[0],
                            strings.text(WALL_PANEL, "heightPanel.title"),
                            |ui| {
                                mixed_optional_drag(
                                    ui,
                                    strings.text(WALL_PANEL, "rectangularWallHeightLabel.text"),
                                    &mut self.height,
                                    0.01..=100_000.0,
                                );
                                mixed_optional_drag(
                                    ui,
                                    strings.text(WALL_PANEL, "slopingWallHeightAtEndLabel.text"),
                                    &mut self.height_at_end,
                                    0.01..=100_000.0,
                                );
                                mixed_drag(
                                    ui,
                                    strings.text(WALL_PANEL, "thicknessLabel.text"),
                                    &mut self.thickness,
                                    0.01..=100_000.0,
                                );
                                mixed_optional_drag(
                                    ui,
                                    strings.text(WALL_PANEL, "arcExtentLabel.text"),
                                    &mut self.arc_extent_degrees,
                                    -360.0..=360.0,
                                )
                                .on_hover_text(
                                    strings.text(WALL_PANEL, "arcExtentSpinner.tooltip"),
                                );
                            },
                        );
                        theme::fieldset(
                            &mut columns[1],
                            strings.text(WALL_PANEL, "topPanel.title"),
                            |ui| {
                                mixed_optional_text(
                                    ui,
                                    strings.text(WALL_PANEL, "patternLabel.text"),
                                    &mut self.pattern,
                                );
                                mixed_optional_color(
                                    ui,
                                    strings.text(WALL_PANEL, "topColorLabel.text"),
                                    &mut self.top_color,
                                );
                            },
                        );
                    });
                });
            dialog_footer(ui, strings, self.has_changes(), &self.error, &mut action);
        });
        escape_action(ctx, action)
    }
}

#[derive(Debug, Clone)]
pub struct RoomDialogState {
    pub selection_count: usize,
    pub name: MixedValue<Option<String>>,
    pub area_visible: MixedValue<bool>,
    pub floor_visible: MixedValue<bool>,
    floor_paint: MixedValue<PaintSnapshot>,
    pub floor_shiny: MixedValue<bool>,
    pub ceiling_visible: MixedValue<bool>,
    ceiling_paint: MixedValue<PaintSnapshot>,
    pub ceiling_shiny: MixedValue<bool>,
    pub ceiling_flat: MixedValue<bool>,
    pub available_textures: Vec<HomeTexture>,
    pub error: Option<String>,
    focus_requested: bool,
}

impl RoomDialogState {
    pub fn from_home(home: &Home) -> Option<Self> {
        let selected = home
            .rooms
            .iter()
            .filter(|room| home.selected_item_ids().contains(&room.id))
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return None;
        }
        Some(Self {
            selection_count: selected.len(),
            name: mixed(&selected, |room| room.name.clone()),
            area_visible: mixed(&selected, |room| room.area_visible),
            floor_visible: mixed(&selected, |room| room.floor_visible),
            floor_paint: MixedValue::from_values(
                selected
                    .iter()
                    .map(|room| PaintSnapshot::wall(room.floor_color, room.floor_texture.as_ref())),
            )
            .expect("selected rooms"),
            floor_shiny: mixed(&selected, |room| room.floor_shininess != 0.0),
            ceiling_visible: mixed(&selected, |room| room.ceiling_visible),
            ceiling_paint: MixedValue::from_values(selected.iter().map(|room| {
                PaintSnapshot::wall(room.ceiling_color, room.ceiling_texture.as_ref())
            }))
            .expect("selected rooms"),
            ceiling_shiny: mixed(&selected, |room| room.ceiling_shininess != 0.0),
            ceiling_flat: mixed(&selected, |room| room.ceiling_flat),
            available_textures: collect_home_textures(home),
            error: None,
            focus_requested: false,
        })
    }

    pub fn has_changes(&self) -> bool {
        [
            self.name.edited,
            self.area_visible.edited,
            self.floor_visible.edited,
            self.floor_paint.edited,
            self.floor_shiny.edited,
            self.ceiling_visible.edited,
            self.ceiling_paint.edited,
            self.ceiling_shiny.edited,
            self.ceiling_flat.edited,
        ]
        .into_iter()
        .any(|edited| edited)
    }

    pub fn build_modification(&self) -> Result<RoomModification, String> {
        let paint = |value: &MixedValue<PaintSnapshot>| {
            if value.edited {
                value.value.surface_paint().map(EditValue::Set)
            } else {
                Ok(EditValue::Keep)
            }
        };
        Ok(RoomModification {
            name: self.name.edit_value(),
            area_visible: self.area_visible.edit_value(),
            floor_visible: self.floor_visible.edit_value(),
            floor_paint: paint(&self.floor_paint)?,
            floor_shininess: map_mixed(&self.floor_shiny, |shiny| if shiny { 0.5 } else { 0.0 }),
            ceiling_visible: self.ceiling_visible.edit_value(),
            ceiling_paint: paint(&self.ceiling_paint)?,
            ceiling_shininess: map_mixed(
                &self.ceiling_shiny,
                |shiny| if shiny { 0.5 } else { 0.0 },
            ),
            ceiling_flat: self.ceiling_flat.edit_value(),
            ..RoomModification::default()
        })
    }

    pub fn show(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> DialogAction {
        let mut action = DialogAction::None;
        theme::modal(egui::Id::new("modify_rooms_dialog")).show(ctx, |ui| {
            theme::apply(ui);
            ui.set_width(620.0);
            if theme::title_bar(ui, strings.text(ROOM_PANEL, "room.title")) {
                action = DialogAction::Cancel;
            }
            theme::fieldset(
                ui,
                strings.text(ROOM_PANEL, "nameAndAreaPanel.title"),
                |ui| {
                    let response = mixed_optional_text(
                        ui,
                        strings.text(ROOM_PANEL, "nameLabel.text"),
                        &mut self.name,
                    );
                    if !self.focus_requested {
                        response.request_focus();
                        self.focus_requested = true;
                    }
                    mixed_checkbox(
                        ui,
                        &mut self.area_visible,
                        strings.text(ROOM_PANEL, "areaVisibleCheckBox.text"),
                    );
                },
            );
            ui.columns(2, |columns| {
                theme::fieldset(&mut columns[0], "", |ui| {
                    mixed_checkbox(
                        ui,
                        &mut self.floor_visible,
                        strings.text(ROOM_PANEL, "floorVisibleCheckBox.text"),
                    );
                    paint_editor(
                        ui,
                        strings.text(ROOM_PANEL, "floorPanel.title"),
                        &mut self.floor_paint,
                        &mut self.floor_shiny,
                        &self.available_textures,
                        strings,
                        PaintLabels {
                            color: strings.text(ROOM_PANEL, "floorColorRadioButton.text"),
                            texture: strings.text(ROOM_PANEL, "floorTextureRadioButton.text"),
                            matt: strings.text(ROOM_PANEL, "floorMattRadioButton.text"),
                            shiny: strings.text(ROOM_PANEL, "floorShinyRadioButton.text"),
                        },
                    );
                });
                theme::fieldset(&mut columns[1], "", |ui| {
                    mixed_checkbox(
                        ui,
                        &mut self.ceiling_visible,
                        strings.text(ROOM_PANEL, "ceilingVisibleCheckBox.text"),
                    );
                    paint_editor(
                        ui,
                        strings.text(ROOM_PANEL, "ceilingPanel.title"),
                        &mut self.ceiling_paint,
                        &mut self.ceiling_shiny,
                        &self.available_textures,
                        strings,
                        PaintLabels {
                            color: strings.text(ROOM_PANEL, "ceilingColorRadioButton.text"),
                            texture: strings.text(ROOM_PANEL, "ceilingTextureRadioButton.text"),
                            matt: strings.text(ROOM_PANEL, "ceilingMattRadioButton.text"),
                            shiny: strings.text(ROOM_PANEL, "ceilingShinyRadioButton.text"),
                        },
                    );
                    mixed_checkbox(
                        ui,
                        &mut self.ceiling_flat,
                        strings.text(ROOM_PANEL, "ceilingFlatCheckBox.text"),
                    );
                });
            });
            dialog_footer(ui, strings, self.has_changes(), &self.error, &mut action);
        });
        escape_action(ctx, action)
    }
}

#[derive(Debug, Clone)]
pub struct PolylineDialogState {
    pub selection_count: usize,
    pub thickness: MixedValue<f32>,
    pub cap_style: MixedValue<PolylineCapStyle>,
    pub join_style: MixedValue<PolylineJoinStyle>,
    pub dash_style: MixedValue<PolylineDashStyle>,
    pub dash_pattern: MixedValue<Vec<f32>>,
    pub dash_offset_percent: MixedValue<f32>,
    pub start_arrow_style: MixedValue<PolylineArrowStyle>,
    pub end_arrow_style: MixedValue<PolylineArrowStyle>,
    pub color: MixedValue<u32>,
    pub visible_in_3d: MixedValue<bool>,
    pub elevation: MixedValue<f32>,
    pub error: Option<String>,
    focus_requested: bool,
}

impl PolylineDialogState {
    pub fn from_home(home: &Home) -> Option<Self> {
        let selected = home
            .polylines
            .iter()
            .filter(|polyline| home.selected_item_ids().contains(&polyline.id))
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return None;
        }
        Some(Self {
            selection_count: selected.len(),
            thickness: mixed(&selected, |polyline| polyline.thickness),
            cap_style: mixed(&selected, |polyline| polyline.cap_style),
            join_style: mixed(&selected, |polyline| polyline.join_style),
            dash_style: mixed(&selected, |polyline| polyline.dash_style),
            dash_pattern: mixed(&selected, |polyline| {
                polyline
                    .dash_pattern
                    .clone()
                    .unwrap_or_else(|| vec![4.0, 2.0])
            }),
            dash_offset_percent: mixed(&selected, |polyline| polyline.dash_offset * 100.0),
            start_arrow_style: mixed(&selected, |polyline| polyline.start_arrow_style),
            end_arrow_style: mixed(&selected, |polyline| polyline.end_arrow_style),
            color: mixed(&selected, |polyline| polyline.color),
            visible_in_3d: mixed(&selected, |polyline| polyline.elevation.is_some()),
            elevation: mixed(&selected, |polyline| polyline.elevation.unwrap_or(0.0)),
            error: None,
            focus_requested: false,
        })
    }

    pub fn has_changes(&self) -> bool {
        [
            self.thickness.edited,
            self.cap_style.edited,
            self.join_style.edited,
            self.dash_style.edited,
            self.dash_pattern.edited,
            self.dash_offset_percent.edited,
            self.start_arrow_style.edited,
            self.end_arrow_style.edited,
            self.color.edited,
            self.visible_in_3d.edited,
            self.elevation.edited,
        ]
        .into_iter()
        .any(|edited| edited)
    }

    pub fn build_modification(&self) -> Result<PolylineModification, String> {
        if self.thickness.edited
            && (!self.thickness.value.is_finite() || self.thickness.value <= 0.0)
        {
            return Err("Thickness must be greater than zero".to_owned());
        }
        if self.dash_pattern.edited
            && (self.dash_pattern.value.is_empty()
                || self
                    .dash_pattern
                    .value
                    .iter()
                    .any(|value| !value.is_finite() || *value <= 0.0))
        {
            return Err("Dash pattern values must be greater than zero".to_owned());
        }
        validate_mixed_finite("dash offset", &self.dash_offset_percent)?;
        validate_mixed_finite("elevation", &self.elevation)?;
        let elevation = if self.visible_in_3d.edited || self.elevation.edited {
            EditValue::Set(self.visible_in_3d.value.then_some(self.elevation.value))
        } else {
            EditValue::Keep
        };
        Ok(PolylineModification {
            thickness: self.thickness.edit_value(),
            cap_style: self.cap_style.edit_value(),
            join_style: self.join_style.edit_value(),
            dash_style: self.dash_style.edit_value(),
            dash_pattern: self.dash_pattern.edit_value(),
            dash_offset: map_mixed(&self.dash_offset_percent, |value| value / 100.0),
            start_arrow_style: self.start_arrow_style.edit_value(),
            end_arrow_style: self.end_arrow_style.edit_value(),
            color: self.color.edit_value(),
            elevation,
        })
    }

    pub fn show(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> DialogAction {
        let mut action = DialogAction::None;
        theme::modal(egui::Id::new("modify_polylines_dialog")).show(ctx, |ui| {
            theme::apply(ui);
            ui.set_width(500.0);
            if theme::title_bar(ui, strings.text(POLYLINE_PANEL, "polyline.title")) {
                action = DialogAction::Cancel;
            }
            let response = mixed_drag(
                ui,
                strings.text(POLYLINE_PANEL, "thicknessLabel.text"),
                &mut self.thickness,
                0.01..=10_000.0,
            );
            if !self.focus_requested {
                response.request_focus();
                self.focus_requested = true;
            }
            enum_combo(
                ui,
                strings.text(POLYLINE_PANEL, "joinStyleLabel.text"),
                &mut self.cap_style,
                &[
                    (PolylineCapStyle::Butt, "━"),
                    (PolylineCapStyle::Square, "■"),
                    (PolylineCapStyle::Round, "●"),
                ],
            );
            enum_combo(
                ui,
                strings.text(POLYLINE_PANEL, "joinStyleLabel.text"),
                &mut self.join_style,
                &[
                    (PolylineJoinStyle::Bevel, "◇"),
                    (PolylineJoinStyle::Miter, "◆"),
                    (PolylineJoinStyle::Round, "●"),
                    (PolylineJoinStyle::Curved, "⌒"),
                ],
            );
            enum_combo(
                ui,
                strings.text(POLYLINE_PANEL, "dashStyleLabel.text"),
                &mut self.dash_style,
                &[
                    (PolylineDashStyle::Solid, "━━━━"),
                    (PolylineDashStyle::Dot, "····"),
                    (PolylineDashStyle::Dash, "— —"),
                    (PolylineDashStyle::DashDot, "— ·"),
                    (PolylineDashStyle::DashDotDot, "— ··"),
                    (PolylineDashStyle::Customized, "…"),
                ],
            );
            if self.dash_style.value == PolylineDashStyle::Customized {
                let mut pattern = self
                    .dash_pattern
                    .value
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                ui.horizontal(|ui| {
                    ui.label(strings.text(POLYLINE_PANEL, "dashStyleLabel.text"));
                    if ui.text_edit_singleline(&mut pattern).changed()
                        && let Some(values) = parse_positive_list(&pattern)
                    {
                        self.dash_pattern.set(values);
                    }
                });
            }
            mixed_drag(
                ui,
                strings.text(POLYLINE_PANEL, "dashOffsetLabel.text"),
                &mut self.dash_offset_percent,
                0.0..=100.0,
            );
            ui.columns(2, |columns| {
                enum_combo(
                    &mut columns[0],
                    strings.text(POLYLINE_PANEL, "arrowsStyleLabel.text"),
                    &mut self.start_arrow_style,
                    &[
                        (PolylineArrowStyle::None, "—"),
                        (PolylineArrowStyle::Delta, "▶"),
                        (PolylineArrowStyle::Open, "▷"),
                        (PolylineArrowStyle::Disc, "●"),
                    ],
                );
                enum_combo(
                    &mut columns[1],
                    strings.text(POLYLINE_PANEL, "arrowsStyleLabel.text"),
                    &mut self.end_arrow_style,
                    &[
                        (PolylineArrowStyle::None, "—"),
                        (PolylineArrowStyle::Delta, "▶"),
                        (PolylineArrowStyle::Open, "▷"),
                        (PolylineArrowStyle::Disc, "●"),
                    ],
                );
            });
            mixed_color(
                ui,
                strings.text(POLYLINE_PANEL, "colorLabel.text"),
                &mut self.color,
            );
            mixed_checkbox(
                ui,
                &mut self.visible_in_3d,
                strings.text(POLYLINE_PANEL, "visibleIn3DViewCheckBox.text"),
            );
            dialog_footer(ui, strings, self.has_changes(), &self.error, &mut action);
        });
        escape_action(ctx, action)
    }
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
    pub pitch_vertical: MixedValue<bool>,
    pub error: Option<String>,
    focus_requested: bool,
}

impl DimensionLineDialogState {
    pub fn from_home(home: &Home) -> Option<Self> {
        let selected = home
            .dimension_lines
            .iter()
            .filter(|line| home.selected_item_ids().contains(&line.id))
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return None;
        }
        Some(Self {
            selection_count: selected.len(),
            x_start: mixed(&selected, |line| line.x_start),
            y_start: mixed(&selected, |line| line.y_start),
            elevation_start: mixed(&selected, |line| line.elevation_start),
            x_end: mixed(&selected, |line| line.x_end),
            y_end: mixed(&selected, |line| line.y_end),
            elevation_end: mixed(&selected, |line| line.elevation_end),
            offset: mixed(&selected, |line| line.offset),
            length_font_size: mixed(&selected, |line| {
                line.length_style
                    .as_ref()
                    .map_or(18.0, |style| style.font_size)
            }),
            color: mixed(&selected, |line| line.color.unwrap_or(0xFF_00_00_00)),
            visible_in_3d: mixed(&selected, |line| line.visible_in_3d),
            pitch_vertical: mixed(&selected, |line| {
                (line.pitch - std::f32::consts::FRAC_PI_2).abs() < 1E-4
            }),
            error: None,
            focus_requested: false,
        })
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
            self.pitch_vertical.edited,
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
            pitch: map_mixed(&self.pitch_vertical, |vertical| {
                if vertical {
                    std::f32::consts::FRAC_PI_2
                } else {
                    0.0
                }
            }),
        })
    }

    pub fn show(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> DialogAction {
        let mut action = DialogAction::None;
        theme::modal(egui::Id::new("modify_dimension_lines_dialog")).show(ctx, |ui| {
            theme::apply(ui);
            ui.set_width(610.0);
            if theme::title_bar(
                ui,
                strings.text(DIMENSION_LINE_PANEL, "dimensionLineModification.title"),
            ) {
                action = DialogAction::Cancel;
            }
            ui.columns(2, |columns| {
                theme::fieldset(
                    &mut columns[0],
                    strings.text(DIMENSION_LINE_PANEL, "startPointPanel.title"),
                    |ui| {
                        let response = mixed_drag(
                            ui,
                            strings.text(DIMENSION_LINE_PANEL, "xLabel.text"),
                            &mut self.x_start,
                            -100_000.0..=100_000.0,
                        );
                        if !self.focus_requested {
                            response.request_focus();
                            self.focus_requested = true;
                        }
                        mixed_drag(
                            ui,
                            strings.text(DIMENSION_LINE_PANEL, "yLabel.text"),
                            &mut self.y_start,
                            -100_000.0..=100_000.0,
                        );
                        mixed_drag(
                            ui,
                            strings.text(DIMENSION_LINE_PANEL, "elevationLabel.text"),
                            &mut self.elevation_start,
                            -100_000.0..=100_000.0,
                        );
                    },
                );
                theme::fieldset(
                    &mut columns[1],
                    strings.text(DIMENSION_LINE_PANEL, "endPointPanel.title"),
                    |ui| {
                        mixed_drag(
                            ui,
                            strings.text(DIMENSION_LINE_PANEL, "xLabel.text"),
                            &mut self.x_end,
                            -100_000.0..=100_000.0,
                        );
                        mixed_drag(
                            ui,
                            strings.text(DIMENSION_LINE_PANEL, "yLabel.text"),
                            &mut self.y_end,
                            -100_000.0..=100_000.0,
                        );
                        mixed_drag(
                            ui,
                            strings.text(DIMENSION_LINE_PANEL, "elevationLabel.text"),
                            &mut self.elevation_end,
                            -100_000.0..=100_000.0,
                        );
                    },
                );
            });
            mixed_drag(
                ui,
                strings.text(DIMENSION_LINE_PANEL, "offsetLabel.text"),
                &mut self.offset,
                -100_000.0..=100_000.0,
            );
            theme::fieldset(
                ui,
                strings.text(DIMENSION_LINE_PANEL, "stylePanel.title"),
                |ui| {
                    mixed_drag(
                        ui,
                        strings.text(DIMENSION_LINE_PANEL, "lengthFontSizeLabel.text"),
                        &mut self.length_font_size,
                        0.01..=1_000.0,
                    );
                    mixed_color(
                        ui,
                        strings.text(DIMENSION_LINE_PANEL, "colorLabel.text"),
                        &mut self.color,
                    );
                },
            );
            theme::fieldset(
                ui,
                strings.text(DIMENSION_LINE_PANEL, "rendering3DPanel.title"),
                |ui| {
                    mixed_checkbox(
                        ui,
                        &mut self.visible_in_3d,
                        strings.text(DIMENSION_LINE_PANEL, "visibleIn3DViewCheckBox.text"),
                    );
                    mixed_checkbox(
                        ui,
                        &mut self.pitch_vertical,
                        strings.text(DIMENSION_LINE_PANEL, "pitch90DegreeRadioButton.text"),
                    );
                },
            );
            dialog_footer(ui, strings, self.has_changes(), &self.error, &mut action);
        });
        escape_action(ctx, action)
    }
}

#[derive(Debug, Clone)]
pub struct LabelDialogState {
    pub selection_count: usize,
    creation_point: Option<glam::Vec2>,
    pub text: MixedValue<String>,
    pub alignment: MixedValue<TextAlignment>,
    pub font_name: MixedValue<Option<String>>,
    pub font_size: MixedValue<f32>,
    font_filter: String,
    pub color: MixedValue<u32>,
    pub visible_in_3d: MixedValue<bool>,
    pub pitch_vertical: MixedValue<bool>,
    pub elevation: MixedValue<f32>,
    pub error: Option<String>,
    focus_requested: bool,
}

impl LabelDialogState {
    fn show_font_picker(&mut self, ui: &mut egui::Ui, strings: &PlanDialogLocalization) {
        use crate::plan_dialog_localization::FONT_NAME_COMBO_BOX;
        let fonts = crate::system_fonts::installed();
        let system = strings.text(FONT_NAME_COMBO_BOX, "systemFontName");
        let current_value = self.font_name.value.clone();
        let current = current_value.as_deref();
        let unavailable = current.filter(|name| !fonts.families().iter().any(|family| family.eq_ignore_ascii_case(name)));
        let selected = if self.font_name.mixed { String::new() }
            else if let Some(name) = unavailable {
                strings.format_text(FONT_NAME_COMBO_BOX, "unavailableFontName", &[sh3d_i18n::FormatArg::String(name)])
            } else { current.unwrap_or(system).to_owned() };
        ui.horizontal(|ui| {
            theme::label(ui, strings.text(LABEL_PANEL, "fontNameLabel.text"));
            egui::ComboBox::from_id_salt("label_font_family").width(250.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .selected_text(selected).show_ui(ui, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.font_filter).hint_text(strings.text(LABEL_PANEL, "fontNameLabel.text")));
                    if ui.selectable_label(!self.font_name.mixed && current.is_none(), system).clicked() {
                        self.font_name.set(None);
                        ui.close();
                    }
                    let filter = self.font_filter.to_lowercase();
                    let names = fonts.families().iter().filter(|name| name.to_lowercase().contains(&filter)).collect::<Vec<_>>();
                    egui::ScrollArea::vertical().max_height(240.0).show_rows(ui, 20.0, names.len(), |ui, rows| {
                        for row in rows {
                            let name = names[row];
                            if ui.selectable_label(self.font_name.value.as_ref() == Some(name), name).clicked() {
                                self.font_name.set(Some(name.clone()));
                                ui.close();
                            }
                        }
                    });
                });
        });
    }

    pub fn from_home(home: &Home) -> Option<Self> {
        let selected = home
            .labels
            .iter()
            .filter(|label| home.selected_item_ids().contains(&label.id))
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return None;
        }
        let style = |label: &&sh3d_core::Label| {
            label.style.clone().unwrap_or(TextStyle {
                font_name: None,
                font_size: 18.0,
                bold: false,
                italic: false,
                alignment: TextAlignment::Center,
            })
        };
        Some(Self {
            selection_count: selected.len(),
            creation_point: None,
            text: mixed(&selected, |label| label.text.clone()),
            alignment: MixedValue::from_values(selected.iter().map(|label| style(label).alignment))
                .expect("selected labels"),
            font_name: MixedValue::from_values(selected.iter().map(|label| style(label).font_name))
                .expect("selected labels"),
            font_size: MixedValue::from_values(selected.iter().map(|label| style(label).font_size))
                .expect("selected labels"),
            font_filter: String::new(),
            color: mixed(&selected, |label| label.color.unwrap_or(0xFF_00_00_00)),
            visible_in_3d: mixed(&selected, |label| label.pitch.is_some()),
            pitch_vertical: mixed(&selected, |label| {
                label
                    .pitch
                    .is_some_and(|pitch| (pitch - std::f32::consts::FRAC_PI_2).abs() < 1E-4)
            }),
            elevation: mixed(&selected, |label| label.elevation),
            error: None,
            focus_requested: false,
        })
    }

    pub fn for_creation(point: glam::Vec2) -> Self {
        Self {
            selection_count: 0,
            creation_point: Some(point),
            text: MixedValue {
                value: String::new(),
                mixed: false,
                edited: true,
            },
            alignment: edited(TextAlignment::Center),
            font_name: edited(None),
            font_size: edited(18.0),
            font_filter: String::new(),
            color: edited(0xFF_00_00_00),
            visible_in_3d: edited(false),
            pitch_vertical: edited(false),
            elevation: edited(0.0),
            error: None,
            focus_requested: false,
        }
    }

    pub fn is_creation(&self) -> bool {
        self.creation_point.is_some()
    }

    pub fn build_created_label(&self, id: sh3d_core::ObjectId) -> Result<sh3d_core::Label, String> {
        let point = self
            .creation_point
            .ok_or_else(|| "This dialog isn't creating a label".to_owned())?;
        if self.text.value.trim().is_empty() {
            return Err("Text may not be blank".to_owned());
        }
        if !self.font_size.value.is_finite() || self.font_size.value <= 0.0 {
            return Err("Font size must be greater than zero".to_owned());
        }
        if !self.elevation.value.is_finite() {
            return Err("Elevation must be finite".to_owned());
        }
        Ok(sh3d_core::Label {
            id,
            properties: Default::default(),
            text: self.text.value.clone(),
            x: point.x,
            y: point.y,
            style: Some(TextStyle {
                font_name: self.font_name.value.clone(),
                font_size: self.font_size.value,
                bold: false,
                italic: false,
                alignment: self.alignment.value,
            }),
            color: Some(self.color.value),
            outline_color: None,
            angle: 0.0,
            pitch: self
                .visible_in_3d
                .value
                .then_some(if self.pitch_vertical.value {
                    std::f32::consts::FRAC_PI_2
                } else {
                    0.0
                }),
            elevation: self.elevation.value,
            level_id: None,
        })
    }

    pub fn has_changes(&self) -> bool {
        [
            self.text.edited,
            self.alignment.edited,
            self.font_name.edited,
            self.font_size.edited,
            self.color.edited,
            self.visible_in_3d.edited,
            self.pitch_vertical.edited,
            self.elevation.edited,
        ]
        .into_iter()
        .any(|edited| edited)
    }

    pub fn build_modification(&self) -> Result<LabelModification, String> {
        if self.font_size.edited
            && (!self.font_size.value.is_finite() || self.font_size.value <= 0.0)
        {
            return Err("Font size must be greater than zero".to_owned());
        }
        validate_mixed_finite("elevation", &self.elevation)?;
        let pitch = if self.visible_in_3d.edited || self.pitch_vertical.edited {
            EditValue::Set(
                self.visible_in_3d
                    .value
                    .then_some(if self.pitch_vertical.value {
                        std::f32::consts::FRAC_PI_2
                    } else {
                        0.0
                    }),
            )
        } else {
            EditValue::Keep
        };
        Ok(LabelModification {
            text: if self.text.value.trim().is_empty() { EditValue::Keep } else { self.text.edit_value() },
            alignment: self.alignment.edit_value(),
            font_name: self.font_name.edit_value(),
            font_size: self.font_size.edit_value(),
            color: self.color.edit_value(),
            pitch,
            elevation: self.elevation.edit_value(),
        })
    }

    pub fn show(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> DialogAction {
        let mut action = DialogAction::None;
        theme::modal(egui::Id::new("modify_labels_dialog")).show(ctx, |ui| {
            theme::apply(ui);
            ui.set_width(510.0);
            let title = if self.is_creation() {
                strings.text(LABEL_PANEL, "labelCreation.title")
            } else {
                strings.text(LABEL_PANEL, "labelModification.title")
            };
            if theme::title_bar(ui, title) {
                action = DialogAction::Cancel;
            }
            theme::fieldset(
                ui,
                strings.text(LABEL_PANEL, "textAndStylePanel.title"),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.label(mixed_label(
                            strings.text(LABEL_PANEL, "textLabel.text"),
                            &self.text,
                        ));
                        let response = ui.add_sized([320.0, 60.0], egui::TextEdit::multiline(&mut self.text.value).desired_rows(3));
                        if response.changed() {
                            self.text.mixed = false;
                            self.text.edited = true;
                        }
                        if !self.focus_requested {
                            response.request_focus();
                            self.focus_requested = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        theme::label(ui, strings.text(LABEL_PANEL, "alignmentLabel.text"));
                        for (alignment, key) in [(TextAlignment::Left, "leftAlignmentRadioButton.text"),
                            (TextAlignment::Center, "centerAlignmentRadioButton.text"),
                            (TextAlignment::Right, "rightAlignmentRadioButton.text")] {
                            if ui.radio(!self.alignment.mixed && self.alignment.value == alignment, strings.text(LABEL_PANEL, key)).clicked() {
                                self.alignment.set(alignment);
                            }
                        }
                    });
                    self.show_font_picker(ui, strings);
                    mixed_length(
                        ui,
                        strings,
                        strings.text(LABEL_PANEL, "fontSizeLabel.text"),
                        &mut self.font_size,
                        5.0..=999.0,
                    );
                    mixed_color(
                        ui,
                        strings.text(LABEL_PANEL, "colorLabel.text"),
                        &mut self.color,
                    );
                },
            );
            theme::fieldset(
                ui,
                strings.text(LABEL_PANEL, "rendering3DPanel.title"),
                |ui| {
                    mixed_checkbox(
                        ui,
                        &mut self.visible_in_3d,
                        strings.text(LABEL_PANEL, "visibleIn3DViewCheckBox.text"),
                    );
                    ui.add_enabled_ui(self.visible_in_3d.value, |ui| {
                        ui.horizontal(|ui| {
                            theme::label(ui, strings.text(LABEL_PANEL, "pitchLabel.text"));
                            for (vertical, key) in [(false, "pitch0DegreeRadioButton.text"), (true, "pitch90DegreeRadioButton.text")] {
                                if ui.radio(!self.pitch_vertical.mixed && self.pitch_vertical.value == vertical, strings.text(LABEL_PANEL, key)).clicked() {
                                    self.pitch_vertical.set(vertical);
                                }
                            }
                        });
                        mixed_length(
                            ui,
                            strings,
                            strings.text(LABEL_PANEL, "elevationLabel.text"),
                            &mut self.elevation,
                            0.0..=strings.maximum_elevation_cm(),
                        );
                    });
                },
            );
            if let Some(error) = self.error.as_deref() {
                theme::error_label(ui, &strings.validation_message(error));
            }
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::button_sized(ui, 70.0, &strings.cancel).clicked() { action = DialogAction::Cancel; }
                if theme::primary_button_sized(ui, 70.0, &strings.ok).clicked() { action = DialogAction::Ok; }
            });
        });
        escape_action(ctx, action)
    }
}

#[derive(Debug, Clone)]
pub struct Home3DAttributesDialogState {
    original: sh3d_core::HomeEnvironment,
    ground: PaintSnapshot,
    sky: PaintSnapshot,
    pub background_image_visible_on_ground_3d: bool,
    pub light_brightness: f32,
    pub walls_transparency: f32,
    pub available_textures: Vec<HomeTexture>,
    pub error: Option<String>,
}

impl Home3DAttributesDialogState {
    pub fn from_home(home: &Home) -> Self {
        Self {
            original: home.environment.clone(),
            ground: PaintSnapshot::environment(
                home.environment.ground_color,
                home.environment.ground_texture.as_ref(),
            ),
            sky: PaintSnapshot::environment(
                home.environment.sky_color,
                home.environment.sky_texture.as_ref(),
            ),
            background_image_visible_on_ground_3d: home
                .environment
                .background_image_visible_on_ground_3d,
            light_brightness: color_brightness(home.environment.light_color),
            walls_transparency: home.environment.walls_alpha,
            available_textures: collect_home_textures(home),
            error: None,
        }
    }

    pub fn has_changes(&self) -> bool {
        self.ground
            != PaintSnapshot::environment(
                self.original.ground_color,
                self.original.ground_texture.as_ref(),
            )
            || self.sky
                != PaintSnapshot::environment(
                    self.original.sky_color,
                    self.original.sky_texture.as_ref(),
                )
            || self.background_image_visible_on_ground_3d
                != self.original.background_image_visible_on_ground_3d
            || self.light_brightness != color_brightness(self.original.light_color)
            || self.walls_transparency != self.original.walls_alpha
    }

    pub fn build_modification(&self) -> Result<Home3DAttributesModification, String> {
        if !self.light_brightness.is_finite() || !self.walls_transparency.is_finite() {
            return Err("Rendering values must be finite".to_owned());
        }
        let ground_texture = match self.ground.choice {
            PaintChoice::Texture => Some(
                self.ground
                    .texture
                    .clone()
                    .ok_or_else(|| "Choose a ground texture before applying".to_owned())?,
            ),
            _ => None,
        };
        let sky_texture = match self.sky.choice {
            PaintChoice::Texture => Some(
                self.sky
                    .texture
                    .clone()
                    .ok_or_else(|| "Choose a sky texture before applying".to_owned())?,
            ),
            _ => None,
        };
        Ok(Home3DAttributesModification {
            ground_color: changed(self.original.ground_color, self.ground.color),
            ground_texture: changed(self.original.ground_texture.clone(), ground_texture),
            background_image_visible_on_ground_3d: changed(
                self.original.background_image_visible_on_ground_3d,
                self.background_image_visible_on_ground_3d,
            ),
            sky_color: changed(self.original.sky_color, self.sky.color),
            sky_texture: changed(self.original.sky_texture.clone(), sky_texture),
            light_color: changed(
                self.original.light_color,
                brightness_color(self.light_brightness),
            ),
            walls_alpha: changed(
                self.original.walls_alpha,
                self.walls_transparency.clamp(0.0, 1.0),
            ),
        })
    }

    pub fn show(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> DialogAction {
        let mut action = DialogAction::None;
        theme::modal(egui::Id::new("modify_3d_attributes_dialog")).show(ctx, |ui| {
            theme::apply(ui);
            ui.set_width(570.0);
            if theme::title_bar(
                ui,
                strings.text(HOME_3D_ATTRIBUTES_PANEL, "home3DAttributes.title"),
            ) {
                action = DialogAction::Cancel;
            }
            ui.columns(2, |columns| {
                environment_paint_editor(
                    &mut columns[0],
                    strings.text(HOME_3D_ATTRIBUTES_PANEL, "groundPanel.title"),
                    &mut self.ground,
                    &self.available_textures,
                    strings,
                    strings.text(HOME_3D_ATTRIBUTES_PANEL, "groundColorRadioButton.text"),
                    strings.text(HOME_3D_ATTRIBUTES_PANEL, "groundTextureRadioButton.text"),
                );
                environment_paint_editor(
                    &mut columns[1],
                    strings.text(HOME_3D_ATTRIBUTES_PANEL, "skyPanel.title"),
                    &mut self.sky,
                    &self.available_textures,
                    strings,
                    strings.text(HOME_3D_ATTRIBUTES_PANEL, "skyColorRadioButton.text"),
                    strings.text(HOME_3D_ATTRIBUTES_PANEL, "skyTextureRadioButton.text"),
                );
            });
            theme::checkbox(
                ui,
                &mut self.background_image_visible_on_ground_3d,
                strings.text(
                    HOME_3D_ATTRIBUTES_PANEL,
                    "backgroundImageVisibleOnGround3DCheckBox.text",
                ),
            );
            theme::fieldset(
                ui,
                strings.text(HOME_3D_ATTRIBUTES_PANEL, "renderingPanel.title"),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.label(strings.text(HOME_3D_ATTRIBUTES_PANEL, "brightnessLabel.text"));
                        ui.add(egui::Slider::new(&mut self.light_brightness, 0.0..=1.0));
                    });
                    ui.horizontal(|ui| {
                        ui.label(strings.text(HOME_3D_ATTRIBUTES_PANEL, "darkLabel.text"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(strings.text(HOME_3D_ATTRIBUTES_PANEL, "brightLabel.text"));
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.label(
                            strings.text(HOME_3D_ATTRIBUTES_PANEL, "wallsTransparencyLabel.text"),
                        );
                        ui.add(egui::Slider::new(&mut self.walls_transparency, 0.0..=1.0));
                    });
                    ui.horizontal(|ui| {
                        ui.label(strings.text(HOME_3D_ATTRIBUTES_PANEL, "opaqueLabel.text"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(strings.text(HOME_3D_ATTRIBUTES_PANEL, "invisibleLabel.text"));
                        });
                    });
                },
            );
            dialog_footer(ui, strings, self.has_changes(), &self.error, &mut action);
        });
        escape_action(ctx, action)
    }
}

fn changed<T: PartialEq>(old: T, new: T) -> EditValue<T> {
    if old == new {
        EditValue::Keep
    } else {
        EditValue::Set(new)
    }
}

fn edited<T>(value: T) -> MixedValue<T> {
    MixedValue {
        value,
        mixed: false,
        edited: true,
    }
}

fn mixed<T, U>(selected: &[&T], value: impl Fn(&T) -> U) -> MixedValue<U>
where
    U: Clone + Default + PartialEq,
{
    MixedValue::from_values(selected.iter().map(|item| value(item)))
        .expect("mixed values require a nonempty selection")
}

fn map_mixed<T, U>(value: &MixedValue<T>, map: impl Fn(T) -> U) -> EditValue<U>
where
    T: Copy,
{
    if value.edited {
        EditValue::Set(map(value.value))
    } else {
        EditValue::Keep
    }
}

fn map_mixed_option_degrees(value: &MixedValue<Option<f32>>) -> EditValue<Option<f32>> {
    if value.edited {
        EditValue::Set(value.value.map(f32::to_radians))
    } else {
        EditValue::Keep
    }
}

fn platform_time_zone() -> String {
    chrono::Local::now().format("%Z").to_string()
}

fn validate_mixed_finite(name: &str, value: &MixedValue<f32>) -> Result<(), String> {
    if value.edited && !value.value.is_finite() {
        Err(format!("{name} must be a finite number"))
    } else {
        Ok(())
    }
}

fn drag_row(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
) -> egui::Response {
    theme::label(ui, label);
    let response = theme::spinner(ui, 96.0, value, range, 0.5);
    ui.end_row();
    response
}

fn mixed_label<T>(label: &str, value: &MixedValue<T>) -> String {
    let _ = value;
    label.to_owned()
}

fn mixed_drag(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut MixedValue<f32>,
    range: std::ops::RangeInclusive<f32>,
) -> egui::Response {
    ui.horizontal(|ui| {
        theme::label(ui, mixed_label(label, value));
        let response = theme::spinner(ui, 96.0, &mut value.value, range, 0.5);
        if response.changed() {
            value.mixed = false;
            value.edited = true;
        }
        response
    })
    .inner
}

fn mixed_length(
    ui: &mut egui::Ui,
    strings: &PlanDialogLocalization,
    label: &str,
    value: &mut MixedValue<f32>,
    range_cm: std::ops::RangeInclusive<f32>,
) -> egui::Response {
    ui.horizontal(|ui| {
        theme::label(ui, label);
        let mut display = strings.centimeter_to_unit(value.value);
        let response = theme::spinner_decimals_nullable(ui, 96.0, &mut display,
            strings.centimeter_to_unit(*range_cm.start())..=strings.centimeter_to_unit(*range_cm.end()),
            strings.length_step(), Some(strings.length_max_decimals()), value.mixed);
        if response.changed() { value.set(strings.unit_to_centimeter(display)); }
        response
    }).inner
}

fn mixed_optional_drag(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut MixedValue<Option<f32>>,
    range: std::ops::RangeInclusive<f32>,
) -> egui::Response {
    ui.horizontal(|ui| {
        let mut enabled = value.value.is_some();
        let checkbox = theme::checkbox(ui, &mut enabled, mixed_label(label, value));
        if checkbox.clicked() {
            value.set(enabled.then_some(1.0));
        }
        if let Some(current) = value.value.as_mut() {
            let response = theme::spinner(ui, 96.0, current, range, 0.5);
            if response.changed() {
                value.mixed = false;
                value.edited = true;
            }
        }
    })
    .response
}

fn mixed_checkbox(ui: &mut egui::Ui, value: &mut MixedValue<bool>, label: &str) {
    let label = mixed_label(label, value);
    let response = theme::checkbox(ui, &mut value.value, label);
    if response.clicked() {
        value.mixed = false;
        value.edited = true;
    }
}

fn mixed_optional_text(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut MixedValue<Option<String>>,
) -> egui::Response {
    ui.horizontal(|ui| {
        theme::label(ui, mixed_label(label, value));
        let mut text = value.value.clone().unwrap_or_default();
        let response = theme::text_field(ui, 220.0, &mut text);
        if response.changed() {
            value.set((!text.is_empty()).then_some(text));
        }
        response
    })
    .inner
}

fn color32(argb: u32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        ((argb >> 16) & 0xFF) as u8,
        ((argb >> 8) & 0xFF) as u8,
        (argb & 0xFF) as u8,
        ((argb >> 24) & 0xFF) as u8,
    )
}

fn argb(color: Color32) -> u32 {
    (u32::from(color.a()) << 24)
        | (u32::from(color.r()) << 16)
        | (u32::from(color.g()) << 8)
        | u32::from(color.b())
}

fn mixed_color(ui: &mut egui::Ui, label: &str, value: &mut MixedValue<u32>) {
    ui.horizontal(|ui| {
        ui.label(mixed_label(label, value));
        let mut color = color32(value.value);
        if ui.color_edit_button_srgba(&mut color).changed() {
            value.set(argb(color));
        }
    });
}

fn mixed_optional_color(ui: &mut egui::Ui, label: &str, value: &mut MixedValue<Option<u32>>) {
    ui.horizontal(|ui| {
        let mut enabled = value.value.is_some();
        if ui
            .checkbox(&mut enabled, mixed_label(label, value))
            .changed()
        {
            value.set(enabled.then_some(0xFF_80_80_80));
        }
        if let Some(current) = value.value.as_mut() {
            let mut color = color32(*current);
            if ui.color_edit_button_srgba(&mut color).changed() {
                *current = argb(color);
                value.mixed = false;
                value.edited = true;
            }
        }
    });
}

fn enum_combo<T>(ui: &mut egui::Ui, label: &str, value: &mut MixedValue<T>, values: &[(T, &str)])
where
    T: Copy + PartialEq,
{
    ui.horizontal(|ui| {
        ui.label(mixed_label(label, value));
        let current = values
            .iter()
            .find_map(|(candidate, label)| (*candidate == value.value).then_some(*label))
            .unwrap_or("");
        egui::ComboBox::from_id_salt(label)
            .selected_text(if value.mixed { "" } else { current })
            .show_ui(ui, |ui| {
                for (candidate, label) in values {
                    if ui
                        .selectable_label(*candidate == value.value && !value.mixed, *label)
                        .clicked()
                    {
                        value.set(*candidate);
                    }
                }
            });
    });
}

struct PaintLabels<'a> {
    color: &'a str,
    texture: &'a str,
    matt: &'a str,
    shiny: &'a str,
}

fn paint_editor(
    ui: &mut egui::Ui,
    title: &str,
    paint: &mut MixedValue<PaintSnapshot>,
    shiny: &mut MixedValue<bool>,
    textures: &[HomeTexture],
    strings: &PlanDialogLocalization,
    labels: PaintLabels<'_>,
) {
    theme::fieldset(ui, title, |ui| {
        ui.horizontal(|ui| {
            for (choice, label) in [
                (
                    PaintChoice::Default,
                    strings.text(WALL_PANEL, "topDefaultColorRadioButton.text"),
                ),
                (PaintChoice::Color, labels.color),
                (PaintChoice::Texture, labels.texture),
            ] {
                if theme::radio(ui, !paint.mixed && paint.value.choice == choice, label).clicked() {
                    paint.value.choice = choice;
                    paint.mixed = false;
                    paint.edited = true;
                }
            }
        });
        match paint.value.choice {
            PaintChoice::Default => {}
            PaintChoice::Color => {
                let mut color = color32(paint.value.color);
                if ui.color_edit_button_srgba(&mut color).changed() {
                    paint.value.color = argb(color);
                    paint.mixed = false;
                    paint.edited = true;
                }
            }
            PaintChoice::Texture => texture_combo(
                ui,
                title,
                &mut paint.value.texture,
                textures,
                strings,
                || {
                    paint.mixed = false;
                    paint.edited = true;
                },
            ),
        }
        let shiny_label = if shiny.value {
            labels.shiny
        } else {
            labels.matt
        };
        mixed_checkbox(ui, shiny, shiny_label);
    });
}

fn environment_paint_editor(
    ui: &mut egui::Ui,
    title: &str,
    paint: &mut PaintSnapshot,
    textures: &[HomeTexture],
    strings: &PlanDialogLocalization,
    color_label: &str,
    texture_label: &str,
) {
    theme::fieldset(ui, title, |ui| {
        ui.horizontal(|ui| {
            if theme::radio(ui, paint.choice == PaintChoice::Color, color_label).clicked() {
                paint.choice = PaintChoice::Color;
            }
            if theme::radio(ui, paint.choice == PaintChoice::Texture, texture_label).clicked() {
                paint.choice = PaintChoice::Texture;
            }
        });
        match paint.choice {
            PaintChoice::Default | PaintChoice::Color => {
                let mut color = color32(paint.color);
                if ui.color_edit_button_srgba(&mut color).changed() {
                    paint.color = argb(color);
                }
            }
            PaintChoice::Texture => {
                texture_combo(ui, title, &mut paint.texture, textures, strings, || {})
            }
        }
    });
}

fn texture_combo(
    ui: &mut egui::Ui,
    id: &str,
    texture: &mut Option<HomeTexture>,
    textures: &[HomeTexture],
    strings: &PlanDialogLocalization,
    mut changed: impl FnMut(),
) {
    let current = texture.as_ref().map_or(
        strings.text(TEXTURE_CHOICE, "availableTexturesLabel.text"),
        |texture| texture.name.as_str(),
    );
    egui::ComboBox::from_id_salt(format!("{id}_texture"))
        .selected_text(current)
        .show_ui(ui, |ui| {
            for candidate in textures {
                if ui
                    .selectable_label(texture.as_ref() == Some(candidate), &candidate.name)
                    .clicked()
                {
                    *texture = Some(candidate.clone());
                    changed();
                }
            }
        });
}

fn baseboard_editor(
    ui: &mut egui::Ui,
    title: &str,
    value: &mut MixedValue<Option<Baseboard>>,
    strings: &PlanDialogLocalization,
) {
    theme::fieldset(ui, title, |ui| {
        let mut enabled = value.value.is_some();
        if theme::checkbox(
            ui,
            &mut enabled,
            strings.text(BASEBOARD_CHOICE, "visibleCheckBox.text"),
        )
        .clicked()
        {
            value.set(enabled.then_some(Baseboard {
                thickness: 1.0,
                height: 7.0,
                color: None,
                texture: None,
            }));
        }
        if let Some(baseboard) = value.value.as_mut() {
            for (label, field) in [
                (
                    strings.text(BASEBOARD_CHOICE, "thicknessLabel.text"),
                    &mut baseboard.thickness,
                ),
                (
                    strings.text(BASEBOARD_CHOICE, "heightLabel.text"),
                    &mut baseboard.height,
                ),
            ] {
                ui.horizontal(|ui| {
                    theme::label(ui, label);
                    if theme::spinner(ui, 90.0, field, 0.01..=1_000.0, 0.5).changed() {
                        value.mixed = false;
                        value.edited = true;
                    }
                });
            }
            let mut color = color32(baseboard.color.unwrap_or(0xFF_80_80_80));
            if ui.color_edit_button_srgba(&mut color).changed() {
                baseboard.color = Some(argb(color));
                baseboard.texture = None;
                value.mixed = false;
                value.edited = true;
            }
        }
    });
}

fn dialog_footer(
    ui: &mut egui::Ui,
    strings: &PlanDialogLocalization,
    has_changes: bool,
    error: &Option<String>,
    action: &mut DialogAction,
) {
    if let Some(error) = error.as_deref() {
        theme::error_label(ui, &strings.validation_message(error));
    }
    ui.add_space(6.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if theme::button_sized(ui, 70.0, &strings.cancel).clicked() {
            *action = DialogAction::Cancel;
        }
        if theme::primary_button_sized(ui, 70.0, &strings.ok).clicked() {
            *action = DialogAction::Ok;
        }
        ui.add_enabled_ui(has_changes, |ui| {
            if theme::button_sized(ui, 70.0, &strings.apply).clicked() {
                *action = DialogAction::Apply;
            }
        });
    });
}

fn escape_action(ctx: &egui::Context, action: DialogAction) -> DialogAction {
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        DialogAction::Cancel
    } else {
        action
    }
}

fn parse_positive_list(value: &str) -> Option<Vec<f32>> {
    let values = value
        .split([',', ';', ' '])
        .filter(|part| !part.is_empty())
        .map(str::parse::<f32>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (!values.is_empty() && values.iter().all(|value| value.is_finite() && *value > 0.0))
        .then_some(values)
}

fn collect_home_textures(home: &Home) -> Vec<HomeTexture> {
    fn push(output: &mut Vec<HomeTexture>, texture: Option<&HomeTexture>) {
        if let Some(texture) = texture
            && !output.contains(texture)
        {
            output.push(texture.clone());
        }
    }
    fn piece_textures(piece: &sh3d_core::HomePieceOfFurniture, output: &mut Vec<HomeTexture>) {
        push(output, piece.texture.as_ref());
        for material in &piece.materials {
            push(output, material.texture.as_ref());
        }
        for child in &piece.children {
            piece_textures(child, output);
        }
    }
    let mut output = Vec::new();
    for piece in &home.furniture {
        piece_textures(piece, &mut output);
    }
    for wall in &home.walls {
        push(&mut output, wall.left_side_texture.as_ref());
        push(&mut output, wall.right_side_texture.as_ref());
        push(
            &mut output,
            wall.left_side_baseboard
                .as_ref()
                .and_then(|baseboard| baseboard.texture.as_ref()),
        );
        push(
            &mut output,
            wall.right_side_baseboard
                .as_ref()
                .and_then(|baseboard| baseboard.texture.as_ref()),
        );
    }
    for room in &home.rooms {
        push(&mut output, room.floor_texture.as_ref());
        push(&mut output, room.ceiling_texture.as_ref());
    }
    push(&mut output, home.environment.ground_texture.as_ref());
    push(&mut output, home.environment.sky_texture.as_ref());
    output
}

fn color_brightness(color: u32) -> f32 {
    let red = ((color >> 16) & 0xFF) as f32;
    let green = ((color >> 8) & 0xFF) as f32;
    let blue = (color & 0xFF) as f32;
    (red + green + blue) / (3.0 * 255.0)
}

fn brightness_color(brightness: f32) -> u32 {
    let channel = (brightness.clamp(0.0, 1.0) * 255.0).round() as u32;
    0xFF_00_00_00 | (channel << 16) | (channel << 8) | channel
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{RawInput, Shape};
    use eframe::epaint::ClippedShape;
    use sh3d_catalog::PreferenceLengthUnit;
    use sh3d_core::{ContentProperty, ObjectId, Polyline, Room, Wall};
    use sh3d_i18n::LabelPlatform;

    fn texture(name: &str) -> HomeTexture {
        HomeTexture {
            catalog_id: None,
            name: name.to_owned(),
            creator: None,
            image: ContentProperty(format!("{name}.png")),
            width: 10.0,
            height: 10.0,
            x_offset: 0.0,
            y_offset: 0.0,
            angle: 0.0,
            scale: 1.0,
            fitting_area: false,
            left_to_right_oriented: true,
        }
    }

    fn wall(id: &str, thickness: f32) -> Wall {
        Wall {
            id: ObjectId::from(id),
            properties: Default::default(),
            x_start: 0.0,
            y_start: 0.0,
            x_end: 100.0,
            y_end: 0.0,
            thickness,
            height: Some(250.0),
            height_at_end: None,
            arc_extent: None,
            level_id: None,
            wall_at_start_id: None,
            wall_at_end_id: None,
            left_side_color: Some(0xFF_AA_BB_CC),
            left_side_texture: None,
            left_side_shininess: 0.0,
            left_side_baseboard: None,
            right_side_color: None,
            right_side_texture: None,
            right_side_shininess: 0.0,
            right_side_baseboard: None,
            symmetric: false,
            pattern: None,
            top_color: None,
        }
    }

    #[test]
    fn mixed_wall_values_remain_keep_until_edited() {
        let mut home = Home::default();
        home.walls = vec![wall("a", 7.5), wall("b", 12.0)];
        home.set_selected_items(vec!["a".into(), "b".into()]);
        let mut state = WallDialogState::from_home(&home).unwrap();
        assert!(state.thickness.mixed);
        assert_eq!(
            state.build_modification().unwrap().thickness,
            EditValue::Keep
        );
        state.thickness.set(9.0);
        assert_eq!(
            state.build_modification().unwrap().thickness,
            EditValue::Set(9.0)
        );
    }

    #[test]
    fn room_texture_choice_builds_textured_surface_edit() {
        let mut home = Home::default();
        home.rooms.push(Room {
            id: "room".into(),
            properties: Default::default(),
            points: vec![
                glam::Vec2::ZERO,
                glam::Vec2::X * 100.0,
                glam::Vec2::Y * 100.0,
            ],
            name: None,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: true,
            area_x_offset: 0.0,
            area_y_offset: 0.0,
            area_style: None,
            area_angle: 0.0,
            floor_visible: true,
            floor_color: None,
            floor_texture: None,
            floor_shininess: 0.0,
            ceiling_visible: true,
            ceiling_color: None,
            ceiling_texture: None,
            ceiling_shininess: 0.0,
            ceiling_flat: true,
            level_id: None,
        });
        home.set_selected_items(vec!["room".into()]);
        let mut state = RoomDialogState::from_home(&home).unwrap();
        let texture = texture("oak");
        state.floor_paint.set(PaintSnapshot {
            choice: PaintChoice::Texture,
            texture: Some(texture.clone()),
            ..PaintSnapshot::default()
        });
        assert_eq!(
            state.build_modification().unwrap().floor_paint,
            EditValue::Set(SurfacePaint::Textured(texture))
        );
    }

    #[test]
    fn polyline_3d_tristate_maps_to_nullable_elevation() {
        let mut home = Home::default();
        home.polylines.push(Polyline {
            id: "line".into(),
            properties: Default::default(),
            points: vec![glam::Vec2::ZERO, glam::Vec2::X],
            thickness: 1.0,
            cap_style: PolylineCapStyle::Butt,
            join_style: PolylineJoinStyle::Miter,
            dash_style: PolylineDashStyle::Solid,
            dash_pattern: None,
            dash_offset: 0.0,
            start_arrow_style: PolylineArrowStyle::None,
            end_arrow_style: PolylineArrowStyle::None,
            closed_path: false,
            color: 0xFF_00_00_00,
            elevation: None,
            level_id: None,
        });
        home.set_selected_items(vec!["line".into()]);
        let mut state = PolylineDialogState::from_home(&home).unwrap();
        state.visible_in_3d.set(true);
        state.elevation.set(42.0);
        assert_eq!(
            state.build_modification().unwrap().elevation,
            EditValue::Set(Some(42.0))
        );
    }

    fn assert_text_is_not_clipped(shape: &Shape, clip_rect: egui::Rect, locale: &str) -> usize {
        match shape {
            Shape::Text(text) => {
                let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                if clip_rect.width() >= 80.0 {
                    assert!(
                        clip_rect.expand(1.0).contains_rect(rect),
                        "{locale}: text rectangle {rect:?} exceeds clip {clip_rect:?}"
                    );
                }
                1
            }
            Shape::Vec(shapes) => shapes
                .iter()
                .map(|shape| assert_text_is_not_clipped(shape, clip_rect, locale))
                .sum(),
            _ => 0,
        }
    }

    fn snapshot_dialog(
        locale: &str,
        profile: egui::Vec2,
        mut show: impl FnMut(&egui::Context, &PlanDialogLocalization),
    ) -> usize {
        let source_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src");
        let strings = PlanDialogLocalization::load(
            &source_root,
            locale,
            PreferenceLengthUnit::Centimeter,
            "Windows 11",
            LabelPlatform::Other,
        )
        .unwrap();
        let context = egui::Context::default();
        let input = || RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, profile)),
            ..RawInput::default()
        };
        let mut first_frame = context.run_ui(input(), |ui| show(ui.ctx(), &strings));
        first_frame.textures_delta.clear();
        let mut output = context.run_ui(input(), |ui| show(ui.ctx(), &strings));
        let text_count = output
            .shapes
            .iter()
            .map(
                |ClippedShape {
                     clip_rect, shape, ..
                 }| { assert_text_is_not_clipped(shape, *clip_rect, locale) },
            )
            .sum();
        output.textures_delta.clear();
        text_count
    }

    #[test]
    fn representative_localized_dialog_snapshots_fit_java_profiles() {
        for (locale, profile) in [
            ("en", egui::Vec2::new(900.0, 780.0)),
            ("de", egui::Vec2::new(1000.0, 800.0)),
            ("ru", egui::Vec2::new(1100.0, 820.0)),
            ("zh_CN", egui::Vec2::new(900.0, 780.0)),
        ] {
            let mut compass = CompassDialogState::from_home(&Home::default());
            assert!(
                snapshot_dialog(locale, profile, |context, strings| {
                    let _ = compass.show(context, strings);
                }) > 0
            );

            let mut home = Home::default();
            home.walls = vec![wall("wall", 10.0)];
            home.set_selected_items(vec!["wall".into()]);
            let mut wall = WallDialogState::from_home(&home).unwrap();
            assert!(
                snapshot_dialog(locale, profile, |context, strings| {
                    let _ = wall.show(context, strings);
                }) > 0
            );

            let mut attributes = Home3DAttributesDialogState::from_home(&Home::default());
            assert!(
                snapshot_dialog(locale, profile, |context, strings| {
                    let _ = attributes.show(context, strings);
                }) > 0
            );
        }
    }

    #[test]
    fn java_panel_oracle_strings_are_pinned() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing",
        );
        for (file, fragments) in [
            (
                "CompassPanel.java",
                vec!["\"compass.title\"", "setNorthDirectionInDegrees"],
            ),
            (
                "WallPanel.java",
                vec!["\"wall.title\"", "MODIFY_LEFT_SIDE_BASEBOARD"],
            ),
            (
                "RoomPanel.java",
                vec!["\"room.title\"", "floorTextureRadioButton"],
            ),
            (
                "PolylinePanel.java",
                vec!["\"polyline.title\"", "dashOffsetSpinner"],
            ),
            (
                "DimensionLinePanel.java",
                vec![
                    "\"dimensionLineModification.title\"",
                    "visibleIn3DViewCheckBox",
                ],
            ),
            (
                "LabelPanel.java",
                vec!["\"labelModification.title\"", "fontNameComboBox"],
            ),
            (
                "Home3DAttributesPanel.java",
                vec!["\"home3DAttributes.title\"", "wallsTransparencySlider"],
            ),
        ] {
            let source = std::fs::read_to_string(root.join(file)).unwrap();
            for fragment in fragments {
                assert!(source.contains(fragment), "{file} missing {fragment}");
            }
        }
    }
}
