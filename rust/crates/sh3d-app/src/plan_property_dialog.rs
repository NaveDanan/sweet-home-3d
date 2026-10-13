//! UI-neutral snapshots and egui dialogs for plan and 3D property actions.
//!
//! Java controllers represent unlike values in a multiple selection with
//! nullable properties. `MixedValue` keeps that distinction explicit: an
//! untouched mixed control produces `EditValue::Keep`, while the first user
//! edit produces `EditValue::Set`.

use std::collections::BTreeMap;

use eframe::egui::{self, Align, Color32, Layout, Vec2};
use sh3d_command::{
    CompassModification, EditValue, Home3DAttributesModification, LabelModification,
    PolylineModification, SurfacePaint, WallModification,
};
use sh3d_core::finishes::{self, Finish, FinishMaps, Surface};
use sh3d_core::{
    Baseboard, ContentProperty, Home, HomeTexture, PolylineArrowStyle, PolylineCapStyle,
    PolylineDashStyle, PolylineJoinStyle, TextAlignment, TextStyle,
};
use sh3d_render::{DEFAULT_WALL_PATTERN, WALL_PATTERN_NAMES};

mod dimension_line_dialog;
mod room_dialog;

pub use dimension_line_dialog::{DimensionLineDialogState, DimensionLineOrientation};
pub use room_dialog::{RoomDialogState, RoomSurfacePaint};

use crate::dialog_theme as theme;
use crate::home_furniture_dialog::{
    FINISH_RADIO_LABEL, FinishPickRequest, FurnitureColorDialogState, FurnitureTextureDialogState,
    PickerAction, TEXTURE_SWATCH_FALLBACK, TextureCatalogRequest, color32_from_java,
    finish_swatch_texture, push_texture, show_color_picker, show_texture_picker,
    texture_swatch_color,
};
use crate::plan_dialog_localization::{
    BASEBOARD_CHOICE, COMPASS_PANEL, HOME_3D_ATTRIBUTES_PANEL, LABEL_PANEL, POLYLINE_PANEL,
    PlanDialogLocalization, TEXTURE_CHOICE, WALL_CONTROLLER, WALL_PANEL,
};
use crate::texture_images::TextureImageCache;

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
    /// A PBR finish picked from the Materials & Finishes window.
    Finish,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct PaintSnapshot {
    choice: PaintChoice,
    color: u32,
    texture: Option<HomeTexture>,
    finish: Option<(Finish, FinishMaps)>,
}

impl PaintSnapshot {
    fn wall(
        color: Option<u32>,
        texture: Option<&HomeTexture>,
        finish: Option<(Finish, FinishMaps)>,
    ) -> Self {
        match (color, texture, finish) {
            (_, Some(_), Some(finish)) => Self {
                choice: PaintChoice::Finish,
                finish: Some(finish),
                ..Self::default()
            },
            (_, Some(texture), None) => Self {
                choice: PaintChoice::Texture,
                texture: Some(texture.clone()),
                ..Self::default()
            },
            (Some(color), None, _) => Self {
                choice: PaintChoice::Color,
                color,
                ..Self::default()
            },
            (None, None, _) => Self {
                choice: PaintChoice::Default,
                color: 0xFF_FF_FF_FF,
                ..Self::default()
            },
        }
    }

    fn environment(color: u32, texture: Option<&HomeTexture>) -> Self {
        texture.map_or(
            Self {
                choice: PaintChoice::Color,
                color,
                ..Self::default()
            },
            |texture| Self {
                choice: PaintChoice::Texture,
                color,
                texture: Some(texture.clone()),
                ..Self::default()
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
            PaintChoice::Finish => self
                .finish
                .clone()
                .map(|(finish, maps)| SurfacePaint::Finished(finish, maps))
                .ok_or_else(|| "Choose a 3D texture before applying".to_owned()),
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum WallShape {
    #[default]
    Rectangular,
    Sloping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WallPaintTarget {
    Left,
    Right,
    Top,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WallSide {
    Left,
    Right,
}

#[derive(Debug, Clone)]
struct WallBaseboardDialog {
    side: WallSide,
    value: MixedValue<Option<Baseboard>>,
}

#[derive(Debug, Clone)]
pub struct WallDialogState {
    pub selection_count: usize,
    pub x_start: MixedValue<f32>,
    pub y_start: MixedValue<f32>,
    pub x_end: MixedValue<f32>,
    pub y_end: MixedValue<f32>,
    pub distance_to_end_point: MixedValue<f32>,
    pub thickness: MixedValue<f32>,
    pub height: MixedValue<Option<f32>>,
    pub height_at_end: MixedValue<Option<f32>>,
    pub arc_extent_degrees: MixedValue<Option<f32>>,
    shape: MixedValue<WallShape>,
    default_height: f32,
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
    pub texture_catalog_labels: BTreeMap<String, String>,
    pub editable_texture_images: Vec<ContentProperty>,
    pub texture_images: TextureImageCache,
    color_dialog: Option<(WallPaintTarget, FurnitureColorDialogState)>,
    texture_dialog: Option<(WallPaintTarget, FurnitureTextureDialogState)>,
    baseboard_dialog: Option<WallBaseboardDialog>,
    finish_pick_request: Option<FinishPickRequest>,
    /// Side waiting for a finish from the Materials & Finishes picker.
    finish_pick_target: Option<WallPaintTarget>,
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
            distance_to_end_point: mixed(&selected, |wall| {
                (wall.x_end - wall.x_start).hypot(wall.y_end - wall.y_start)
            }),
            thickness: mixed(&selected, |wall| wall.thickness),
            height: mixed(&selected, |wall| {
                Some(wall.height.unwrap_or(home.wall_height))
            }),
            height_at_end: mixed(&selected, |wall| {
                Some(
                    wall.height_at_end
                        .unwrap_or(wall.height.unwrap_or(home.wall_height)),
                )
            }),
            arc_extent_degrees: if selected.len() == 1 {
                MixedValue {
                    value: Some(selected[0].arc_extent.map_or(0.0, f32::to_degrees)),
                    mixed: false,
                    edited: false,
                }
            } else {
                MixedValue::from_values(
                    selected
                        .iter()
                        .map(|wall| wall.arc_extent.map(f32::to_degrees)),
                )
                .expect("selected walls")
            },
            shape: mixed(&selected, |wall| {
                if wall.height_at_end.is_some() {
                    WallShape::Sloping
                } else {
                    WallShape::Rectangular
                }
            }),
            default_height: home.wall_height,
            left_paint: MixedValue::from_values(selected.iter().map(|wall| {
                PaintSnapshot::wall(
                    wall.left_side_color,
                    wall.left_side_texture.as_ref(),
                    finishes::read(*wall, Surface::WallLeft),
                )
            }))
            .expect("selected walls"),
            right_paint: MixedValue::from_values(selected.iter().map(|wall| {
                PaintSnapshot::wall(
                    wall.right_side_color,
                    wall.right_side_texture.as_ref(),
                    finishes::read(*wall, Surface::WallRight),
                )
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
            texture_images: TextureImageCache::default(),
            texture_catalog_labels: BTreeMap::new(),
            editable_texture_images: Vec::new(),
            color_dialog: None,
            texture_dialog: None,
            baseboard_dialog: None,
            finish_pick_request: None,
            finish_pick_target: None,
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
            self.shape.edited,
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
        let height_at_end = if self.shape.edited {
            match self.shape.value {
                WallShape::Rectangular => EditValue::Set(None),
                WallShape::Sloping => EditValue::Set(Some(
                    self.height_at_end
                        .value
                        .or(self.height.value)
                        .unwrap_or(self.default_height),
                )),
            }
        } else {
            self.height_at_end.edit_value()
        };
        Ok(WallModification {
            x_start: self.x_start.edit_value(),
            y_start: self.y_start.edit_value(),
            x_end: self.x_end.edit_value(),
            y_end: self.y_end.edit_value(),
            thickness: self.thickness.edit_value(),
            height: self.height.edit_value(),
            height_at_end,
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

    pub fn set_distance_to_end_point(&mut self, distance: f32) {
        if self.selection_count != 1
            || self.x_start.mixed
            || self.y_start.mixed
            || self.x_end.mixed
            || self.y_end.mixed
            || !distance.is_finite()
        {
            return;
        }
        let angle =
            (self.y_end.value - self.y_start.value).atan2(self.x_end.value - self.x_start.value);
        self.x_end.set(self.x_start.value + distance * angle.cos());
        self.y_end.set(self.y_start.value + distance * angle.sin());
        self.distance_to_end_point.set(distance);
    }

    fn update_distance_to_end_point(&mut self) {
        if self.x_start.mixed || self.y_start.mixed || self.x_end.mixed || self.y_end.mixed {
            self.distance_to_end_point.mixed = true;
            return;
        }
        self.distance_to_end_point.value =
            (self.x_end.value - self.x_start.value).hypot(self.y_end.value - self.y_start.value);
        self.distance_to_end_point.mixed = false;
    }

    fn select_shape(&mut self, shape: WallShape) {
        if shape == WallShape::Sloping
            && (self.height_at_end.mixed || self.height_at_end.value.is_none())
        {
            self.height_at_end
                .set(Some(self.height.value.unwrap_or(self.default_height)));
        }
        self.shape.set(shape);
    }

    fn open_color_dialog(&mut self, target: WallPaintTarget) {
        let color = match target {
            WallPaintTarget::Left => self.left_paint.value.color,
            WallPaintTarget::Right => self.right_paint.value.color,
            WallPaintTarget::Top => self.top_color.value.unwrap_or(0xFF_80_80_80),
        };
        self.color_dialog = Some((target, FurnitureColorDialogState::new(color)));
    }

    fn open_texture_dialog(&mut self, target: WallPaintTarget) {
        let texture = match target {
            WallPaintTarget::Left => self.left_paint.value.texture.clone(),
            WallPaintTarget::Right => self.right_paint.value.texture.clone(),
            WallPaintTarget::Top => return,
        };
        self.texture_dialog = Some((target, FurnitureTextureDialogState::new(texture)));
    }

    pub fn take_texture_catalog_request(&mut self) -> Option<TextureCatalogRequest> {
        self.texture_dialog
            .as_mut()
            .and_then(|(_, dialog)| dialog.catalog_request.take())
    }

    fn open_finish_picker(&mut self, target: WallPaintTarget) {
        let (paint, label) = match target {
            WallPaintTarget::Left => (&self.left_paint, "Wall left side"),
            WallPaintTarget::Right => (&self.right_paint, "Wall right side"),
            WallPaintTarget::Top => return,
        };
        self.finish_pick_request = Some(FinishPickRequest {
            label: label.to_owned(),
            current: paint.value.finish.clone(),
        });
        self.finish_pick_target = Some(target);
    }

    /// Request to open the Materials & Finishes picker for a wall side.
    pub fn take_finish_pick_request(&mut self) -> Option<FinishPickRequest> {
        self.finish_pick_request.take()
    }

    pub fn finish_pick_pending(&self) -> bool {
        self.finish_pick_target.is_some()
    }

    /// Result of the Materials & Finishes picker for the requested side.
    pub fn set_finish(&mut self, finish: Finish, maps: FinishMaps) {
        let Some(target) = self.finish_pick_target.take() else {
            return;
        };
        let paint = match target {
            WallPaintTarget::Left => &mut self.left_paint,
            WallPaintTarget::Right => &mut self.right_paint,
            WallPaintTarget::Top => return,
        };
        paint.value.finish = Some((finish, maps));
        paint.value.choice = PaintChoice::Finish;
        paint.mixed = false;
        paint.edited = true;
    }

    pub fn cancel_finish_pick(&mut self) {
        self.finish_pick_target = None;
    }

    pub fn add_imported_texture(&mut self, texture: HomeTexture) {
        if !self.editable_texture_images.contains(&texture.image) {
            self.editable_texture_images.push(texture.image.clone());
        }
        push_texture(&mut self.available_textures, &texture);
        if let Some((_, dialog)) = self.texture_dialog.as_mut() {
            dialog.selected = Some(texture);
            dialog.scroll_to_selection = true;
            dialog.search.clear();
        }
    }

    pub fn remove_catalog_texture(&mut self, image: &ContentProperty) {
        self.available_textures
            .retain(|texture| &texture.image != image);
        self.editable_texture_images
            .retain(|candidate| candidate != image);
        if let Some((_, dialog)) = self.texture_dialog.as_mut()
            && dialog
                .selected
                .as_ref()
                .is_some_and(|texture| &texture.image == image)
        {
            dialog.selected = None;
        }
    }

    fn apply_color(&mut self, target: WallPaintTarget, color: u32) {
        match target {
            WallPaintTarget::Left => {
                self.left_paint.value.color = color;
                self.left_paint.value.choice = PaintChoice::Color;
                self.left_paint.mixed = false;
                self.left_paint.edited = true;
            }
            WallPaintTarget::Right => {
                self.right_paint.value.color = color;
                self.right_paint.value.choice = PaintChoice::Color;
                self.right_paint.mixed = false;
                self.right_paint.edited = true;
            }
            WallPaintTarget::Top => self.top_color.set(Some(color)),
        }
    }

    fn apply_texture(&mut self, target: WallPaintTarget, texture: Option<HomeTexture>) {
        let paint = match target {
            WallPaintTarget::Left => &mut self.left_paint,
            WallPaintTarget::Right => &mut self.right_paint,
            WallPaintTarget::Top => return,
        };
        paint.value.texture = texture;
        paint.value.choice = PaintChoice::Texture;
        paint.mixed = false;
        paint.edited = true;
    }

    fn open_baseboard_dialog(&mut self, side: WallSide) {
        let value = match side {
            WallSide::Left => self.left_baseboard.clone(),
            WallSide::Right => self.right_baseboard.clone(),
        };
        self.baseboard_dialog = Some(WallBaseboardDialog { side, value });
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
        let mut child_shown = false;
        let child_open = self.baseboard_dialog.is_some()
            || self.color_dialog.is_some()
            || self.texture_dialog.is_some()
            || self.finish_pick_target.is_some();
        theme::modal(egui::Id::new("modify_walls_dialog"))
            .java_style()
            .fit_content_width()
            .show(ctx, |ui| {
                theme::apply(ui);
                if child_open {
                    ui.disable();
                }
                let sloping_label_width = [
                    strings.text(WALL_PANEL, "slopingWallHeightAtStartLabel.text"),
                    strings.text(WALL_PANEL, "slopingWallHeightAtEndLabel.text"),
                ]
                .into_iter()
                .map(|label| {
                    ui.painter()
                        .layout_no_wrap(
                            label.to_owned(),
                            egui::FontId::proportional(theme::FONT_SIZE),
                            theme::palette().label_text,
                        )
                        .size()
                        .x
                })
                .fold(0.0_f32, f32::max);
                let rectangular_label_width = ui.painter().layout_no_wrap(
                    strings.text(WALL_PANEL, "rectangularWallHeightLabel.text").to_owned(),
                    egui::FontId::proportional(theme::FONT_SIZE),
                    theme::palette().label_text,
                ).size().x;
                let dialog_width = (10.0 * 2.0
                    + rectangular_label_width + sloping_label_width
                    + 96.0 * 2.0 + 32.0).max(398.0);
                ui.set_width(dialog_width);
                if theme::title_bar(ui, strings.text(WALL_PANEL, "wall.title")) && !child_open {
                    action = DialogAction::Cancel;
                }
                egui::Frame::NONE
                    .inner_margin(egui::Margin {
                        left: 1,
                        right: 1,
                        top: 10,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        // Leave room for the window title, the buttons and the
                        // taskbar; taller monitors fit the whole dialog.
                        let scroll_height = (ctx.input(|input| input.viewport().monitor_size)
                            .unwrap_or(Vec2::new(900.0, 800.0)).y - 120.0)
                            .clamp(300.0, 800.0);
                        egui::ScrollArea::vertical()
                            .max_height(scroll_height)
                            // When the sections overflow, take the whole
                            // budget instead of whatever the first frame left.
                            .min_scrolled_height(scroll_height)
                            .show(ui, |ui| {
                                ui.add_space(6.0);
                                let points_enabled = self.selection_count == 1;
                                let mut coordinates_changed = false;
                                wall_fieldset(
                                    ui,
                                    strings.text(WALL_PANEL, "startPointPanel.title"),
                                    |ui| {
                                        ui.add_enabled_ui(points_enabled, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 5.0;
                                                let response = mixed_length_sized(
                                                    ui,
                                                    strings,
                                                    strings.text(WALL_PANEL, "xLabel.text"),
                                                    &mut self.x_start,
                                                    -strings.maximum_length_cm()
                                                        ..=strings.maximum_length_cm(),
                                                    133.0,
                                                    Some(50.0),
                                                );
                                                coordinates_changed |= response.changed();
                                                coordinates_changed |= mixed_length_sized(
                                                    ui,
                                                    strings,
                                                    strings.text(WALL_PANEL, "yLabel.text"),
                                                    &mut self.y_start,
                                                    -strings.maximum_length_cm()
                                                        ..=strings.maximum_length_cm(),
                                                    133.0,
                                                    Some(50.0),
                                                )
                                                .changed();
                                            });
                                        });
                                    },
                                );
                                ui.add_space(12.0);
                                let mut distance_changed = false;
                                wall_fieldset(
                                    ui,
                                    strings.text(WALL_PANEL, "endPointPanel.title"),
                                    |ui| {
                                        ui.add_enabled_ui(points_enabled, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 5.0;
                                                coordinates_changed |= mixed_length_sized(
                                                    ui,
                                                    strings,
                                                    strings.text(WALL_PANEL, "xLabel.text"),
                                                    &mut self.x_end,
                                                    -strings.maximum_length_cm()
                                                        ..=strings.maximum_length_cm(),
                                                    137.0,
                                                    Some(42.0),
                                                )
                                                .changed();
                                                coordinates_changed |= mixed_length_sized(
                                                    ui,
                                                    strings,
                                                    strings.text(WALL_PANEL, "yLabel.text"),
                                                    &mut self.y_end,
                                                    -strings.maximum_length_cm()
                                                        ..=strings.maximum_length_cm(),
                                                    156.0,
                                                    Some(32.0),
                                                )
                                                .changed();
                                            });
                                            ui.add_space(8.0);
                                            distance_changed = mixed_length_right_aligned(
                                                ui,
                                                strings,
                                                strings.text(
                                                    WALL_PANEL,
                                                    "distanceToEndPointLabel.text",
                                                ),
                                                &mut self.distance_to_end_point,
                                                strings.minimum_length_cm()
                                                    ..=2.0_f32.sqrt()
                                                        * 2.0
                                                        * strings.maximum_length_cm(),
                                            )
                                            .changed();
                                        });
                                    },
                                );
                                if distance_changed {
                                    self.set_distance_to_end_point(
                                        self.distance_to_end_point.value,
                                    );
                                } else if coordinates_changed {
                                    self.update_distance_to_end_point();
                                }

                                ui.add_space(8.0);
                                let mut left_events = WallPaintEvents::default();
                                let mut right_events = WallPaintEvents::default();
                                ui.columns(2, |columns| {
                                    left_events = wall_paint_editor(
                                        &mut columns[0],
                                        strings.text(WALL_PANEL, "leftSidePanel.title"),
                                        &mut self.left_paint,
                                        &mut self.left_shiny,
                                        &mut self.texture_images,
                                        PaintLabels {
                                            color: strings
                                                .text(WALL_PANEL, "leftSideColorRadioButton.text"),
                                            texture: strings.text(
                                                WALL_PANEL,
                                                "leftSideTextureRadioButton.text",
                                            ),
                                            matt: strings
                                                .text(WALL_PANEL, "leftSideMattRadioButton.text"),
                                            shiny: strings
                                                .text(WALL_PANEL, "leftSideShinyRadioButton.text"),
                                            baseboard: strings.text(
                                                WALL_PANEL,
                                                "MODIFY_LEFT_SIDE_BASEBOARD.Name",
                                            ),
                                        },
                                    );
                                    right_events = wall_paint_editor(
                                        &mut columns[1],
                                        strings.text(WALL_PANEL, "rightSidePanel.title"),
                                        &mut self.right_paint,
                                        &mut self.right_shiny,
                                        &mut self.texture_images,
                                        PaintLabels {
                                            color: strings
                                                .text(WALL_PANEL, "rightSideColorRadioButton.text"),
                                            texture: strings.text(
                                                WALL_PANEL,
                                                "rightSideTextureRadioButton.text",
                                            ),
                                            matt: strings
                                                .text(WALL_PANEL, "rightSideMattRadioButton.text"),
                                            shiny: strings
                                                .text(WALL_PANEL, "rightSideShinyRadioButton.text"),
                                            baseboard: strings.text(
                                                WALL_PANEL,
                                                "MODIFY_RIGHT_SIDE_BASEBOARD.Name",
                                            ),
                                        },
                                    );
                                });
                                if left_events.open_color {
                                    self.open_color_dialog(WallPaintTarget::Left);
                                }
                                if left_events.open_texture {
                                    self.open_texture_dialog(WallPaintTarget::Left);
                                }
                                if left_events.open_finish {
                                    self.open_finish_picker(WallPaintTarget::Left);
                                }
                                if left_events.open_baseboard {
                                    self.open_baseboard_dialog(WallSide::Left);
                                }
                                if right_events.open_color {
                                    self.open_color_dialog(WallPaintTarget::Right);
                                }
                                if right_events.open_texture {
                                    self.open_texture_dialog(WallPaintTarget::Right);
                                }
                                if right_events.open_finish {
                                    self.open_finish_picker(WallPaintTarget::Right);
                                }
                                if right_events.open_baseboard {
                                    self.open_baseboard_dialog(WallSide::Right);
                                }

                                ui.add_space(8.0);
                                let open_top_color = wall_top_editor(
                                    ui,
                                    strings,
                                    &mut self.pattern,
                                    &mut self.top_color,
                                );
                                if open_top_color {
                                    self.open_color_dialog(WallPaintTarget::Top);
                                }

                                ui.add_space(10.0);
                                let mut selected_shape = None;
                                wall_fieldset(
                                    ui,
                                    strings.text(WALL_PANEL, "heightPanel.title"),
                                    |ui| {
                                        let shape = (!self.shape.mixed).then_some(self.shape.value);
                                        let left_width = 10.0 + rectangular_label_width + 96.0 + 6.0;
                                        let right_width = 10.0 + sloping_label_width + 96.0 + 6.0;
                                        let origin = ui.cursor().min;
                                        let mut columns = [
                                            ui.new_child(
                                                egui::UiBuilder::new()
                                                    .max_rect(egui::Rect::from_min_size(
                                                        origin, Vec2::new(left_width, 90.0),
                                                    ))
                                                    .id_salt("rectangular_height")
                                                    .layout(Layout::top_down(Align::Min)),
                                            ),
                                            ui.new_child(
                                                egui::UiBuilder::new()
                                                    .max_rect(egui::Rect::from_min_size(
                                                        origin + Vec2::new(left_width + 10.0, 0.0),
                                                        Vec2::new(right_width, 90.0),
                                                    ))
                                                    .id_salt("sloping_height")
                                                    .layout(Layout::top_down(Align::Min)),
                                            ),
                                        ];
                                        {
                                            if theme::radio(
                                                &mut columns[0],
                                                shape == Some(WallShape::Rectangular),
                                                strings.text(
                                                    WALL_PANEL,
                                                    "rectangularWallRadioButton.text",
                                                ),
                                            )
                                            .clicked()
                                            {
                                                selected_shape = Some(WallShape::Rectangular);
                                            }
                                            columns[0].add_enabled_ui(
                                                shape == Some(WallShape::Rectangular),
                                                |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.add_space(10.0);
                                                        mixed_optional_length(
                                                            ui,
                                                            strings,
                                                            strings.text(
                                                                WALL_PANEL,
                                                                "rectangularWallHeightLabel.text",
                                                            ),
                                                            &mut self.height,
                                                            strings.minimum_length_cm()
                                                                ..=strings.maximum_length_cm(),
                                                            rectangular_label_width,
                                                        );
                                                    });
                                                },
                                            );
                                            if theme::radio(
                                                &mut columns[1],
                                                shape == Some(WallShape::Sloping),
                                                strings.text(
                                                    WALL_PANEL,
                                                    "slopingWallRadioButton.text",
                                                ),
                                            )
                                            .clicked()
                                            {
                                                selected_shape = Some(WallShape::Sloping);
                                            }
                                            columns[1].add_enabled_ui(
                                                shape == Some(WallShape::Sloping),
                                                |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.add_space(10.0);
                                                        mixed_optional_length(
                                                            ui,
                                                            strings,
                                                            strings.text(
                                                                WALL_PANEL,
                                                                "slopingWallHeightAtStartLabel.text",
                                                            ),
                                                            &mut self.height,
                                                            0.0..=strings.maximum_length_cm(),
                                                            sloping_label_width,
                                                        );
                                                    });
                                                    ui.add_space(8.0);
                                                    ui.horizontal(|ui| {
                                                        ui.add_space(10.0);
                                                        mixed_optional_length(
                                                            ui,
                                                            strings,
                                                            strings.text(
                                                                WALL_PANEL,
                                                                "slopingWallHeightAtEndLabel.text",
                                                            ),
                                                            &mut self.height_at_end,
                                                            0.0..=strings.maximum_length_cm(),
                                                            sloping_label_width,
                                                        );
                                                    });
                                                },
                                            );
                                        }
                                        let used = columns[0].min_rect().union(columns[1].min_rect());
                                        ui.advance_cursor_after_rect(used);
                                    },
                                );
                                if let Some(shape) = selected_shape {
                                    self.select_shape(shape);
                                }

                                ui.add_space(12.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(24.0);
                                    let thickness_response = mixed_length(
                                        ui,
                                        strings,
                                        strings.text(WALL_PANEL, "thicknessLabel.text"),
                                        &mut self.thickness,
                                        strings.minimum_length_cm()
                                            ..=strings.maximum_length_cm() / 10.0,
                                    );
                                    if !self.focus_requested {
                                        thickness_response.request_focus();
                                        self.focus_requested = true;
                                    }
                                    ui.add_space(10.0);
                                    ui.add_enabled_ui(points_enabled, |ui| {
                                        mixed_optional_number(
                                            ui,
                                            strings.text(WALL_PANEL, "arcExtentLabel.text"),
                                            &mut self.arc_extent_degrees,
                                            -270.0..=270.0,
                                            5.0,
                                        )
                                        .on_hover_text(
                                            strings.text(WALL_PANEL, "arcExtentSpinner.tooltip"),
                                        );
                                    });
                                });

                                ui.add_space(16.0);
                                wall_orientation(ui, strings);
                            });

                        if let Some(error) = self.error.as_deref() {
                            theme::error_label(ui, &strings.validation_message(error));
                        }
                        ui.add_space(16.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if theme::button_sized(ui, 72.0, &strings.cancel).clicked() {
                                action = DialogAction::Cancel;
                            }
                            if theme::primary_button_sized(ui, 72.0, &strings.ok).clicked() {
                                action = DialogAction::Ok;
                            }
                        });
                        if !child_open && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                            action = DialogAction::Ok;
                        }
                    });
                // Create the chooser while the wall viewport is active. A
                // sibling of the wall window may be hidden behind it and
                // cannot block input in the wall dialog.
                child_shown = self.show_baseboard_dialog(ui.ctx(), strings)
                    || self.show_color_dialog(ui.ctx(), strings)
                    || self.show_texture_dialog(ui.ctx(), strings)
                    || self.finish_pick_target.is_some();
                if !child_shown && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    action = DialogAction::Cancel;
                }
            });
        if child_shown {
            DialogAction::None
        } else {
            action
        }
    }

    fn show_baseboard_dialog(
        &mut self,
        ctx: &egui::Context,
        strings: &PlanDialogLocalization,
    ) -> bool {
        let Some(mut dialog) = self.baseboard_dialog.take() else {
            return false;
        };
        let (id, title) = match dialog.side {
            WallSide::Left => (
                "wall_left_baseboard_dialog",
                strings.text(WALL_PANEL, "leftSideBaseboardDialog.title"),
            ),
            WallSide::Right => (
                "wall_right_baseboard_dialog",
                strings.text(WALL_PANEL, "rightSideBaseboardDialog.title"),
            ),
        };
        let mut child_action = DialogAction::None;
        theme::modal(egui::Id::new(id))
            .java_style()
            .fit_content_width()
            .show(ctx, |ui| {
                theme::apply(ui);
                ui.set_width(270.0);
                if theme::title_bar(ui, title) {
                    child_action = DialogAction::Cancel;
                }
                theme::body(ui, |ui| {
                    baseboard_editor(ui, "", &mut dialog.value, strings);
                    ui.add_space(10.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if theme::button_sized(ui, 72.0, &strings.cancel).clicked() {
                            child_action = DialogAction::Cancel;
                        }
                        if theme::primary_button_sized(ui, 72.0, &strings.ok).clicked() {
                            child_action = DialogAction::Ok;
                        }
                    });
                });
            });
        match child_action {
            DialogAction::Ok => match dialog.side {
                WallSide::Left => self.left_baseboard = dialog.value,
                WallSide::Right => self.right_baseboard = dialog.value,
            },
            DialogAction::Cancel => {}
            DialogAction::Apply | DialogAction::None => self.baseboard_dialog = Some(dialog),
        }
        true
    }

    fn show_color_dialog(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> bool {
        let Some((target, mut dialog)) = self.color_dialog.take() else {
            return false;
        };
        let (id, title) = match target {
            WallPaintTarget::Left => (
                "wall_left_color_dialog",
                strings.text(WALL_PANEL, "leftSideColorDialog.title"),
            ),
            WallPaintTarget::Right => (
                "wall_right_color_dialog",
                strings.text(WALL_PANEL, "rightSideColorDialog.title"),
            ),
            WallPaintTarget::Top => (
                "wall_top_color_dialog",
                strings.text(WALL_PANEL, "topColorDialog.title"),
            ),
        };
        match show_color_picker(ctx, id, title, &mut dialog, strings) {
            PickerAction::Ok => self.apply_color(target, dialog.color()),
            PickerAction::Cancel => {}
            PickerAction::None => self.color_dialog = Some((target, dialog)),
        }
        true
    }

    fn show_texture_dialog(
        &mut self,
        ctx: &egui::Context,
        strings: &PlanDialogLocalization,
    ) -> bool {
        let Some((target, mut dialog)) = self.texture_dialog.take() else {
            return false;
        };
        let (id, title) = match target {
            WallPaintTarget::Left => (
                "wall_left_texture_dialog",
                strings.text(WALL_CONTROLLER, "leftSideTextureTitle"),
            ),
            WallPaintTarget::Right => (
                "wall_right_texture_dialog",
                strings.text(WALL_CONTROLLER, "rightSideTextureTitle"),
            ),
            WallPaintTarget::Top => return false,
        };
        let action = show_texture_picker(
            ctx,
            id,
            title,
            &mut dialog,
            &self.available_textures,
            &self.texture_catalog_labels,
            &self.editable_texture_images,
            &mut self.texture_images,
            strings,
        );
        match action {
            PickerAction::Ok => self.apply_texture(target, dialog.selected),
            PickerAction::Cancel => {}
            PickerAction::None => {
                self.texture_dialog = Some((target, dialog));
            }
        }
        true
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
        let unavailable = current.filter(|name| {
            !fonts
                .families()
                .iter()
                .any(|family| family.eq_ignore_ascii_case(name))
        });
        let selected = if self.font_name.mixed {
            String::new()
        } else if let Some(name) = unavailable {
            strings.format_text(
                FONT_NAME_COMBO_BOX,
                "unavailableFontName",
                &[sh3d_i18n::FormatArg::String(name)],
            )
        } else {
            current.unwrap_or(system).to_owned()
        };
        ui.horizontal(|ui| {
            theme::label(ui, strings.text(LABEL_PANEL, "fontNameLabel.text"));
            egui::ComboBox::from_id_salt("label_font_family")
                .width(250.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.font_filter)
                            .hint_text(strings.text(LABEL_PANEL, "fontNameLabel.text")),
                    );
                    if ui
                        .selectable_label(!self.font_name.mixed && current.is_none(), system)
                        .clicked()
                    {
                        self.font_name.set(None);
                        ui.close();
                    }
                    let filter = self.font_filter.to_lowercase();
                    let names = fonts
                        .families()
                        .iter()
                        .filter(|name| name.to_lowercase().contains(&filter))
                        .collect::<Vec<_>>();
                    egui::ScrollArea::vertical().max_height(240.0).show_rows(
                        ui,
                        20.0,
                        names.len(),
                        |ui, rows| {
                            for row in rows {
                                let name = names[row];
                                if ui
                                    .selectable_label(
                                        self.font_name.value.as_ref() == Some(name),
                                        name,
                                    )
                                    .clicked()
                                {
                                    self.font_name.set(Some(name.clone()));
                                    ui.close();
                                }
                            }
                        },
                    );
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
            text: if self.text.value.trim().is_empty() {
                EditValue::Keep
            } else {
                self.text.edit_value()
            },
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
                        let response = ui.add_sized(
                            [320.0, 60.0],
                            egui::TextEdit::multiline(&mut self.text.value).desired_rows(3),
                        );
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
                        for (alignment, key) in [
                            (TextAlignment::Left, "leftAlignmentRadioButton.text"),
                            (TextAlignment::Center, "centerAlignmentRadioButton.text"),
                            (TextAlignment::Right, "rightAlignmentRadioButton.text"),
                        ] {
                            if ui
                                .radio(
                                    !self.alignment.mixed && self.alignment.value == alignment,
                                    strings.text(LABEL_PANEL, key),
                                )
                                .clicked()
                            {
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
                            for (vertical, key) in [
                                (false, "pitch0DegreeRadioButton.text"),
                                (true, "pitch90DegreeRadioButton.text"),
                            ] {
                                if ui
                                    .radio(
                                        !self.pitch_vertical.mixed
                                            && self.pitch_vertical.value == vertical,
                                        strings.text(LABEL_PANEL, key),
                                    )
                                    .clicked()
                                {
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
                if theme::button_sized(ui, 70.0, &strings.cancel).clicked() {
                    action = DialogAction::Cancel;
                }
                if theme::primary_button_sized(ui, 70.0, &strings.ok).clicked() {
                    action = DialogAction::Ok;
                }
            });
        });
        escape_action(ctx, action)
    }
}

#[derive(Debug, Clone)]
pub struct Home3DAttributesDialogState {
    pub realistic_sky: sh3d_core::sky::SkySettings,
    pub sky_time_text: String,
    pub sky_time_context: crate::sky_controls::SkyTimeContext,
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
            realistic_sky: home.environment.sky_settings().unwrap_or_default(),
            sky_time_text: crate::sky_controls::time_text(&home.environment.sky_settings().unwrap_or_default()),
            sky_time_context: crate::sky_controls::SkyTimeContext::from_home(home),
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
            || self.realistic_sky != self.original.sky_settings().unwrap_or_default()
            || crate::sky_controls::validate_time(&self.realistic_sky, &self.sky_time_text).is_err()
    }

    pub fn build_modification(&self) -> Result<Home3DAttributesModification, String> {
        self.realistic_sky.validate()?;
        crate::sky_controls::validate_time(&self.realistic_sky, &self.sky_time_text)?;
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
            realistic_sky: changed(self.original.sky_settings().unwrap_or_default(), self.realistic_sky.clone()),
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
            theme::fieldset(ui, "Sky, clouds and daylight", |ui| {
                crate::sky_controls::show(ui, &mut self.realistic_sky, &mut self.sky_time_text, &self.sky_time_context);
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
    mixed_length_sized(ui, strings, label, value, range_cm, 96.0, None)
}

fn mixed_length_sized(
    ui: &mut egui::Ui,
    strings: &PlanDialogLocalization,
    label: &str,
    value: &mut MixedValue<f32>,
    range_cm: std::ops::RangeInclusive<f32>,
    width: f32,
    label_width: Option<f32>,
) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if let Some(width) = label_width {
            theme::label_sized(ui, width, label);
        } else {
            theme::label(ui, label);
        }
        let mut display = strings.centimeter_to_unit(value.value);
        let response = theme::spinner_decimals_with_precision(
            ui,
            width,
            &mut display,
            strings.centimeter_to_unit(*range_cm.start())
                ..=strings.centimeter_to_unit(*range_cm.end()),
            strings.length_step(),
            strings.length_min_decimals(),
            Some(strings.length_max_decimals()),
            value.mixed,
        );
        if response.changed() {
            value.set(strings.unit_to_centimeter(display));
        }
        response
    })
    .inner
}

fn mixed_length_right_aligned(
    ui: &mut egui::Ui,
    strings: &PlanDialogLocalization,
    label: &str,
    value: &mut MixedValue<f32>,
    range_cm: std::ops::RangeInclusive<f32>,
) -> egui::Response {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mut display = strings.centimeter_to_unit(value.value);
            let response = theme::spinner_decimals_with_precision(
                ui,
                156.0,
                &mut display,
                strings.centimeter_to_unit(*range_cm.start())
                    ..=strings.centimeter_to_unit(*range_cm.end()),
                strings.length_step(),
                strings.length_min_decimals(),
                Some(strings.length_max_decimals()),
                value.mixed,
            );
            theme::single_line_label(ui, label);
            if response.changed() {
                value.set(strings.unit_to_centimeter(display));
            }
            response
        })
        .inner
    })
    .inner
}

fn mixed_optional_length(
    ui: &mut egui::Ui,
    strings: &PlanDialogLocalization,
    label: &str,
    value: &mut MixedValue<Option<f32>>,
    range_cm: std::ops::RangeInclusive<f32>,
    label_width: f32,
) -> egui::Response {
    ui.horizontal(|ui| {
        theme::label_sized(ui, label_width, label);
        let mut display = strings.centimeter_to_unit(value.value.unwrap_or(*range_cm.start()));
        let response = theme::spinner_decimals_with_precision(
            ui,
            96.0,
            &mut display,
            strings.centimeter_to_unit(*range_cm.start())
                ..=strings.centimeter_to_unit(*range_cm.end()),
            strings.length_step(),
            strings.length_min_decimals(),
            Some(strings.length_max_decimals()),
            value.mixed || value.value.is_none(),
        );
        if response.changed() {
            value.set(Some(strings.unit_to_centimeter(display)));
        }
        response
    })
    .inner
}

fn mixed_optional_number(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut MixedValue<Option<f32>>,
    range: std::ops::RangeInclusive<f32>,
    speed: f32,
) -> egui::Response {
    ui.horizontal(|ui| {
        theme::single_line_label(ui, label);
        let mut display = value.value.unwrap_or(*range.start());
        let response = theme::spinner_decimals_nullable(
            ui,
            72.0,
            &mut display,
            range,
            speed,
            Some(1),
            value.mixed || value.value.is_none(),
        );
        if response.changed() {
            value.set(Some(display));
        }
        response
    })
    .inner
}

fn mixed_checkbox(ui: &mut egui::Ui, value: &mut MixedValue<bool>, label: &str) {
    let label = mixed_label(label, value);
    let response = theme::checkbox(ui, &mut value.value, label);
    if response.clicked() {
        value.mixed = false;
        value.edited = true;
    }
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
    baseboard: &'a str,
}

#[derive(Debug, Default, Clone, Copy)]
struct WallPaintEvents {
    open_color: bool,
    open_texture: bool,
    open_finish: bool,
    open_baseboard: bool,
}

fn wall_fieldset<R>(
    ui: &mut egui::Ui,
    title: &str,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    theme::fieldset_with_padding(ui, title, 6, contents)
}

fn wall_paint_editor(
    ui: &mut egui::Ui,
    title: &str,
    paint: &mut MixedValue<PaintSnapshot>,
    shiny: &mut MixedValue<bool>,
    images: &mut TextureImageCache,
    labels: PaintLabels<'_>,
) -> WallPaintEvents {
    let mut events = WallPaintEvents::default();
    wall_fieldset(ui, title, |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let radio = theme::radio(
                ui,
                !paint.mixed && paint.value.choice == PaintChoice::Color,
                labels.color,
            );
            if radio.clicked() {
                paint.value.choice = PaintChoice::Color;
                paint.mixed = false;
                paint.edited = true;
            }
            ui.add_space((102.0 - radio.rect.width()).max(5.0));
            events.open_color = theme::color_preview_sized(
                ui,
                ui.available_width().max(64.0),
                color32_from_java(paint.value.color),
                Vec2::new(24.0, 9.0),
            )
            .clicked();
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let radio = theme::radio(
                ui,
                !paint.mixed && paint.value.choice == PaintChoice::Texture,
                labels.texture,
            );
            if radio.clicked() {
                paint.value.choice = PaintChoice::Texture;
                paint.mixed = false;
                paint.edited = true;
            }
            ui.add_space((102.0 - radio.rect.width()).max(5.0));
            events.open_texture = wall_texture_swatch(
                ui,
                ui.available_width().max(64.0),
                paint.value.texture.as_ref(),
                images,
            );
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let radio = theme::radio(
                ui,
                !paint.mixed && paint.value.choice == PaintChoice::Finish,
                FINISH_RADIO_LABEL,
            );
            if radio.clicked() {
                paint.value.choice = PaintChoice::Finish;
                paint.mixed = false;
                paint.edited = true;
            }
            ui.add_space((102.0 - radio.rect.width()).max(5.0));
            let finish_texture = finish_swatch_texture(paint.value.finish.as_ref());
            events.open_finish = wall_texture_swatch(
                ui,
                ui.available_width().max(64.0),
                finish_texture.as_ref(),
                images,
            );
        });
        wall_separator(ui);
        ui.horizontal(|ui| {
            if theme::radio(ui, !shiny.mixed && !shiny.value, labels.matt).clicked() {
                shiny.set(false);
            }
            ui.add_space(46.0);
            if theme::radio(ui, !shiny.mixed && shiny.value, labels.shiny).clicked() {
                shiny.set(true);
            }
        });
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            let width = 134.0;
            ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
            events.open_baseboard = theme::button_sized(ui, width, labels.baseboard).clicked();
        });
    });
    events
}

fn wall_texture_swatch(
    ui: &mut egui::Ui,
    width: f32,
    texture: Option<&HomeTexture>,
    images: &mut TextureImageCache,
) -> bool {
    let fallback = texture.map_or(TEXTURE_SWATCH_FALLBACK, texture_swatch_color);
    let image = texture.and_then(|texture| {
        images
            .texture(ui.ctx(), &texture.image)
            .map(egui::TextureHandle::id)
    });
    theme::texture_preview_sized(ui, width, fallback, image, Vec2::new(12.0, 12.0)).clicked()
}

fn wall_separator(ui: &mut egui::Ui) {
    ui.add_space(3.0);
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 2.0), egui::Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.top(),
        egui::Stroke::new(1.0, Color32::from_gray(160)),
    );
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        egui::Stroke::new(1.0, Color32::WHITE),
    );
    ui.add_space(3.0);
}

fn wall_top_editor(
    ui: &mut egui::Ui,
    strings: &PlanDialogLocalization,
    pattern: &mut MixedValue<Option<String>>,
    top_color: &mut MixedValue<Option<u32>>,
) -> bool {
    let mut open_color = false;
    wall_fieldset(ui, strings.text(WALL_PANEL, "topPanel.title"), |ui| {
        ui.horizontal(|ui| {
            ui.add_space(theme::RADIO_WIDTH);
            theme::single_line_label(ui, strings.text(WALL_PANEL, "patternLabel.text"));
            ui.add_space(8.0);
            wall_pattern_combo(ui, pattern);
        });
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.add_space(theme::RADIO_WIDTH);
            theme::single_line_label(ui, strings.text(WALL_PANEL, "topColorLabel.text"));
            if theme::radio(
                ui,
                !top_color.mixed && top_color.value.is_none(),
                strings.text(WALL_PANEL, "topDefaultColorRadioButton.text"),
            )
            .clicked()
            {
                top_color.set(None);
            }
            ui.add_space(8.0);
            if theme::radio(
                ui,
                !top_color.mixed && top_color.value.is_some(),
                strings.text(WALL_PANEL, "topColorRadioButton.text"),
            )
            .clicked()
            {
                top_color.set(Some(top_color.value.unwrap_or(0xFF_80_80_80)));
            }
            open_color = theme::color_preview_sized(
                ui,
                42.0,
                color32_from_java(top_color.value.unwrap_or(0xFF_FF_FF_FF)),
                Vec2::new(24.0, 9.0),
            )
            .clicked();
        });
    });
    open_color
}

fn wall_pattern_combo(ui: &mut egui::Ui, pattern: &mut MixedValue<Option<String>>) {
    let current = pattern
        .value
        .as_deref()
        .unwrap_or(DEFAULT_WALL_PATTERN)
        .to_owned();
    let response = egui::ComboBox::from_id_salt("wall_pattern_combo")
        .width(78.0)
        .selected_text(if pattern.mixed { "" } else { "          " })
        .show_ui(ui, |ui| {
            for name in WALL_PATTERN_NAMES {
                let response =
                    ui.selectable_label(!pattern.mixed && current == name, "                    ");
                paint_wall_pattern(ui, response.rect.shrink2(Vec2::new(6.0, 3.0)), name);
                if response.clicked() {
                    pattern.set(Some(name.to_owned()));
                }
            }
        });
    if !pattern.mixed {
        paint_wall_pattern(
            ui,
            response.response.rect.shrink2(Vec2::new(20.0, 4.0)),
            &current,
        );
    }
}

fn paint_wall_pattern(ui: &egui::Ui, rect: egui::Rect, pattern: &str) {
    let rect = egui::Rect::from_min_max(
        rect.min,
        egui::pos2((rect.left() + 41.0).min(rect.right()), rect.bottom()),
    );
    let key = egui::Id::new(("wall_dialog_pattern", pattern));
    let texture = ui
        .ctx()
        .data(|data| data.get_temp::<egui::TextureHandle>(key))
        .unwrap_or_else(|| {
            let source = sh3d_render::wall_pattern_image(pattern)
                .or_else(|| sh3d_render::wall_pattern_image(DEFAULT_WALL_PATTERN))
                .expect("bundled Java wall pattern");
            let mut pixels = Vec::with_capacity(60 * 20 * 4);
            for y in 0..20 {
                for x in 0..60 {
                    let index = ((y % source.height_px) * source.width_px + x % source.width_px)
                        as usize
                        * 4;
                    pixels.extend_from_slice(&source.rgba8[index..index + 4]);
                }
            }
            let texture = ui.ctx().load_texture(
                format!("wall-dialog-pattern-{pattern}"),
                egui::ColorImage::from_rgba_unmultiplied([60, 20], &pixels),
                egui::TextureOptions::NEAREST,
            );
            ui.ctx()
                .data_mut(|data| data.insert_temp(key, texture.clone()));
            texture
        });
    ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
    ui.painter().image(
        texture.id(),
        rect,
        egui::Rect::from_min_max(
            egui::Pos2::ZERO,
            egui::pos2(rect.width() / 60.0, rect.height() / 20.0),
        ),
        Color32::BLACK,
    );
}
fn wall_orientation(ui: &mut egui::Ui, strings: &PlanDialogLocalization) {
    let (start, end, description) = strings.wall_orientation();
    let bold_family = egui::FontFamily::Name("sh3d_windows_tahoma_bold".into());
    let label_font = egui::FontId::new(
        theme::FONT_SIZE,
        if ui.fonts(|fonts| fonts.families().contains(&bold_family)) {
            bold_family
        } else {
            egui::FontFamily::Proportional
        },
    );
    let key = egui::Id::new("java_wall_orientation_image");
    let texture = ui.ctx().data_mut(|data| data.get_temp::<egui::TextureHandle>(key))
        .unwrap_or_else(|| {
            let pixels = image::load_from_memory(include_bytes!(
                "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/resources/wallOrientation.png"
            )).expect("bundled Java wall orientation image").into_rgba8();
            let texture = ui.ctx().load_texture(
                "java-wall-orientation",
                egui::ColorImage::from_rgba_unmultiplied(
                    [pixels.width() as usize, pixels.height() as usize], pixels.as_raw(),
                ),
                egui::TextureOptions::NEAREST,
            );
            ui.ctx().data_mut(|data| data.insert_temp(key, texture.clone()));
            texture
        });
    let content_width = 270.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(((ui.available_width() - content_width) / 2.0).max(0.0));
        ui.allocate_ui_with_layout(Vec2::new(40.0, 63.0), Layout::top_down(Align::Max), |ui| {
            ui.label(egui::RichText::new(start).font(label_font.clone()).strong());
            ui.add_space(31.0);
            ui.label(egui::RichText::new(end).font(label_font).strong());
        });
        ui.add_space(6.0);
        ui.add(egui::Image::new((texture.id(), Vec2::new(30.0, 63.0))));
        ui.add_space(4.0);
        ui.add_sized(Vec2::new(190.0, 63.0), egui::Label::new(description).wrap());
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
            PaintChoice::Default | PaintChoice::Color | PaintChoice::Finish => {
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
    fn wall_distance_moves_end_point_along_its_direction() {
        let mut home = Home::default();
        let mut selected = wall("wall", 10.0);
        selected.x_end = 3.0;
        selected.y_end = 4.0;
        home.walls.push(selected);
        home.set_selected_items(vec!["wall".into()]);

        let mut state = WallDialogState::from_home(&home).unwrap();
        assert_eq!(state.distance_to_end_point.value, 5.0);
        state.set_distance_to_end_point(10.0);

        assert!((state.x_end.value - 6.0).abs() < 0.0001);
        assert!((state.y_end.value - 8.0).abs() < 0.0001);
        let modification = state.build_modification().unwrap();
        let EditValue::Set(x_end) = modification.x_end else {
            panic!("distance edit must set the X end point");
        };
        let EditValue::Set(y_end) = modification.y_end else {
            panic!("distance edit must set the Y end point");
        };
        assert!((x_end - 6.0).abs() < 0.0001);
        assert!((y_end - 8.0).abs() < 0.0001);
    }

    #[test]
    fn wall_finish_picker_click_opens_a_child_of_the_wall_window() {
        use std::{
            cell::{Cell, RefCell},
            collections::HashMap,
            rc::Rc,
        };
        for (target, textured, picker) in [
            (WallPaintTarget::Left, false, "wall_left_color_dialog"),
            (WallPaintTarget::Right, false, "wall_right_color_dialog"),
            (WallPaintTarget::Top, false, "wall_top_color_dialog"),
            (WallPaintTarget::Left, true, "wall_left_texture_dialog"),
            (WallPaintTarget::Right, true, "wall_right_texture_dialog"),
        ] {
            let source_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src");
            let strings = PlanDialogLocalization::load(
                &source_root,
                "en",
                PreferenceLengthUnit::Meter,
                "Windows 11",
                LabelPlatform::Other,
            )
            .unwrap();
            let mut home = Home::default();
            let mut selected = wall("wall", 23.0);
            selected.right_side_color = Some(0xFF_22_44_66);
            selected.top_color = Some(0xFF_66_55_44);
            if textured {
                selected.left_side_texture = Some(texture("Oak"));
                selected.right_side_texture = Some(texture("Stone"));
            }
            let color = if textured {
                texture_swatch_color(match target {
                    WallPaintTarget::Left => selected.left_side_texture.as_ref().unwrap(),
                    _ => selected.right_side_texture.as_ref().unwrap(),
                })
            } else {
                color32_from_java(match target {
                    WallPaintTarget::Left => selected.left_side_color.unwrap(),
                    WallPaintTarget::Right => selected.right_side_color.unwrap(),
                    WallPaintTarget::Top => selected.top_color.unwrap(),
                })
            };
            home.walls.push(selected);
            home.set_selected_items(vec!["wall".into()]);
            let before = home.walls.clone();
            let mut dialog = WallDialogState::from_home(&home).unwrap();
            dialog.available_textures = vec![texture("Oak"), texture("Stone")];
            let ctx = egui::Context::default();
            ctx.set_embed_viewports(false);
            let parents = Rc::new(RefCell::new(HashMap::new()));
            let frames = Rc::new(RefCell::new(HashMap::new()));
            let events = Rc::new(RefCell::new(
                HashMap::<egui::ViewportId, Vec<egui::Event>>::new(),
            ));
            let time = Rc::new(Cell::new(0.0));
            let (target_parents, target_frames, target_events, target_time) = (
                parents.clone(),
                frames.clone(),
                events.clone(),
                time.clone(),
            );
            egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
                target_parents
                    .borrow_mut()
                    .insert(viewport.ids.this, viewport.ids.parent);
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(700.0, 800.0));
                let mut input = RawInput {
                    viewport_id: viewport.ids.this,
                    screen_rect: Some(rect),
                    time: Some(target_time.get()),
                    events: target_events
                        .borrow_mut()
                        .remove(&viewport.ids.this)
                        .unwrap_or_default(),
                    ..Default::default()
                };
                input.viewports.insert(
                    viewport.ids.this,
                    egui::ViewportInfo {
                        parent: Some(viewport.ids.parent),
                        monitor_size: Some(Vec2::new(1200.0, 1000.0)),
                        inner_rect: Some(rect),
                        outer_rect: Some(rect),
                        native_pixels_per_point: Some(1.0),
                        ..Default::default()
                    },
                );
                let mut frame = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
                target_frames
                    .borrow_mut()
                    .insert(viewport.ids.this, frame.shapes.clone());
                frame.textures_delta.clear();
            });
            let draw = |dialog: &mut WallDialogState| {
                time.set(time.get() + 0.2);
                let mut frame = ctx.run_ui(
                    RawInput {
                        time: Some(time.get()),
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(1200.0, 1000.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        assert_eq!(dialog.show(ui.ctx(), &strings), DialogAction::None);
                    },
                );
                frame.textures_delta.clear();
            };
            for _ in 0..3 {
                draw(&mut dialog);
            }
            let wall_id = egui::ViewportId(egui::Id::new("modify_walls_dialog"));
            fn swatch_center(shape: &Shape, color: Color32) -> Option<egui::Pos2> {
                match shape {
                    Shape::Rect(rect) if rect.fill == color => Some(rect.rect.center()),
                    Shape::Vec(shapes) => {
                        shapes.iter().find_map(|shape| swatch_center(shape, color))
                    }
                    _ => None,
                }
            }
            fn text_center(shape: &Shape, value: &str) -> Option<egui::Pos2> {
                match shape {
                    Shape::Text(text) if text.galley.job.text == value => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    Shape::Vec(shapes) => shapes.iter().find_map(|shape| text_center(shape, value)),
                    _ => None,
                }
            }
            let pointer = frames.borrow()[&wall_id]
                .iter()
                .find_map(|shape| swatch_center(&shape.shape, color))
                .expect("wall finish swatch");
            let click = |dialog: &mut WallDialogState, id, pointer| {
                for pressed in [true, false] {
                    events.borrow_mut().insert(
                        id,
                        vec![
                            egui::Event::PointerMoved(pointer),
                            egui::Event::PointerButton {
                                pos: pointer,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                    );
                    draw(dialog);
                }
            };
            let key = |dialog: &mut WallDialogState, id, key| {
                events.borrow_mut().insert(
                    id,
                    vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                );
                draw(dialog);
            };
            click(&mut dialog, wall_id, pointer);
            let picker_id = egui::ViewportId(egui::Id::new(picker));
            assert_eq!(
                parents.borrow().get(&picker_id),
                Some(&wall_id),
                "the picker must belong to the wall window so it opens above it and blocks its controls"
            );
            let expected_labels: &[&str] = if textured {
                &[
                    "Available textures:",
                    "Chosen texture:",
                    "Search:",
                    "Oak",
                    "Stone",
                ]
            } else {
                &["Palettes", "HSV", "HSL", "RGB", "CMYK"]
            };
            for label in expected_labels {
                assert!(
                    frames.borrow()[&picker_id].iter().any(|shape| text_center(
                        &shape.shape,
                        label
                    )
                    .is_some()),
                    "missing {label} in {picker}"
                );
            }
            key(&mut dialog, picker_id, egui::Key::Escape);
            assert!(dialog.color_dialog.is_none() && dialog.texture_dialog.is_none());
            assert!(
                !dialog.has_changes(),
                "Cancel must leave the wall finish unchanged"
            );
            draw(&mut dialog);
            click(&mut dialog, wall_id, pointer);
            let mut chosen = texture("Stone");
            chosen.x_offset = 0.2;
            chosen.y_offset = 0.3;
            chosen.angle = 45_f32.to_radians();
            chosen.scale = 1.5;
            if textured {
                let row = frames.borrow()[&picker_id]
                    .iter()
                    .find_map(|shape| text_center(&shape.shape, "Stone"))
                    .unwrap();
                click(&mut dialog, picker_id, row);
                assert_eq!(
                    dialog
                        .texture_dialog
                        .as_ref()
                        .unwrap()
                        .1
                        .selected
                        .as_ref()
                        .unwrap()
                        .name,
                    "Stone"
                );
                dialog.texture_dialog.as_mut().unwrap().1.selected = Some(chosen.clone());
            } else {
                dialog.color_dialog.as_mut().unwrap().1 =
                    FurnitureColorDialogState::new(0xFF_12_34_56);
            }
            key(&mut dialog, picker_id, egui::Key::Enter);
            assert!(dialog.color_dialog.is_none() && dialog.texture_dialog.is_none());
            let modification = dialog.build_modification().unwrap();
            let expected_paint = EditValue::Set(if textured {
                SurfacePaint::Textured(chosen.clone())
            } else {
                SurfacePaint::Colored(Some(0xFF_12_34_56))
            });
            match target {
                WallPaintTarget::Left => {
                    assert_eq!(modification.left_side_paint, expected_paint);
                    assert_eq!(modification.right_side_paint, EditValue::Keep);
                    assert_eq!(modification.top_color, EditValue::Keep);
                }
                WallPaintTarget::Right => {
                    assert_eq!(modification.right_side_paint, expected_paint);
                    assert_eq!(modification.left_side_paint, EditValue::Keep);
                    assert_eq!(modification.top_color, EditValue::Keep);
                }
                WallPaintTarget::Top => {
                    assert_eq!(modification.top_color, EditValue::Set(Some(0xFF_12_34_56)));
                    assert_eq!(modification.left_side_paint, EditValue::Keep);
                    assert_eq!(modification.right_side_paint, EditValue::Keep);
                }
            }
            let mut history = sh3d_undo::ContextUndoHistory::new();
            sh3d_command::WallController::modify_selected(&mut home, &mut history, &modification)
                .unwrap();
            assert_ne!(home.walls, before);
            let after = home.walls.clone();
            history.undo(&mut home).unwrap();
            assert_eq!(home.walls, before);
            history.redo(&mut home).unwrap();
            assert_eq!(home.walls, after);
        }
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
        state.floor_paint.set_texture(Some(texture.clone()));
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
                    let vertically_visible =
                        rect.bottom() >= clip_rect.top() && rect.top() <= clip_rect.bottom();
                    assert!(
                        rect.left() >= clip_rect.left() - 1.0
                            && rect.right() <= clip_rect.right() + 1.0
                            && (!vertically_visible
                                || (rect.top() >= clip_rect.top() - 1.0
                                    && rect.bottom() <= clip_rect.bottom() + 1.0)),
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
    fn wall_dialog_shows_every_section_without_scrolling_on_a_standard_monitor() {
        fn visible_text(shape: &Shape, clip: egui::Rect, output: &mut Vec<String>) {
            match shape {
                Shape::Text(text)
                    if clip
                        .contains_rect(egui::Rect::from_min_size(text.pos, text.galley.size())) =>
                {
                    output.push(text.galley.job.text.clone())
                }
                Shape::Vec(shapes) => {
                    for shape in shapes {
                        visible_text(shape, clip, output);
                    }
                }
                _ => {}
            }
        }
        let source_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("sweethome3d-code-r9047-trunk/SweetHome3D/src");
        let strings = PlanDialogLocalization::load(
            &source_root,
            "en",
            PreferenceLengthUnit::Meter,
            "Windows 11",
            LabelPlatform::Other,
        )
        .unwrap();
        let mut home = Home::default();
        home.walls.push(wall("wall", 23.0));
        home.set_selected_items(vec!["wall".into()]);
        let mut dialog = WallDialogState::from_home(&home).unwrap();
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let captured = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let target = captured.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let size = Vec2::new(426.0, 694.0);
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let mut input = RawInput {
                viewport_id: viewport.ids.this,
                screen_rect: Some(rect),
                ..Default::default()
            };
            input.viewports.insert(
                viewport.ids.this,
                egui::ViewportInfo {
                    parent: Some(viewport.ids.parent),
                    monitor_size: Some(Vec2::new(900.0, 800.0)),
                    inner_rect: Some(rect),
                    outer_rect: Some(rect),
                    native_pixels_per_point: Some(1.0),
                    ..Default::default()
                },
            );
            let mut frame = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
            let mut texts = target.borrow_mut();
            texts.clear();
            for shape in &frame.shapes {
                visible_text(&shape.shape, shape.clip_rect, &mut texts);
            }
            frame.textures_delta.clear();
        });
        for _ in 0..3 {
            let mut input = RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(900.0, 800.0),
                )),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .monitor_size = Some(Vec2::new(900.0, 800.0));
            let mut frame = ctx.run_ui(input, |ui| {
                dialog.show(ui.ctx(), &strings);
            });
            frame.textures_delta.clear();
        }
        let texts = captured.borrow();
        for key in [
            "startPointPanel.title",
            "endPointPanel.title",
            "leftSidePanel.title",
            "rightSidePanel.title",
            "topPanel.title",
            "heightPanel.title",
            "thicknessLabel.text",
        ] {
            let expected = strings.text(WALL_PANEL, key);
            assert!(
                texts.iter().any(|text| text == expected),
                "missing visible {expected}: {texts:?}"
            );
        }
        assert!(texts.iter().any(|text| text == &strings.ok));
        assert!(texts.iter().any(|text| text == &strings.cancel));
    }

    #[test]
    fn representative_localized_dialog_snapshots_fit_java_profiles() {
        // Profiles start from the Java dialog sizes plus the 3D Texture row
        // that the Rust dialogs add to every paint panel.
        for (locale, profile) in [
            ("en", egui::Vec2::new(900.0, 810.0)),
            ("de", egui::Vec2::new(1000.0, 830.0)),
            ("ru", egui::Vec2::new(1100.0, 850.0)),
            ("zh_CN", egui::Vec2::new(900.0, 810.0)),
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

            let mut home = Home::default();
            home.dimension_lines.push(sh3d_core::DimensionLine {
                id: "dimension".into(),
                properties: Default::default(),
                x_start: 17.6,
                y_start: 1492.6,
                elevation_start: 0.0,
                x_end: 782.6,
                y_end: 1492.6,
                elevation_end: 0.0,
                offset: -27.0,
                end_mark_size: 10.0,
                pitch: 0.0,
                length_style: None,
                color: None,
                visible_in_3d: false,
                level_id: None,
            });
            home.set_selected_items(vec!["dimension".into()]);
            let mut dimension = DimensionLineDialogState::from_home(&home).unwrap();
            assert!(
                snapshot_dialog(locale, profile, |context, strings| {
                    let _ = dimension.show(context, strings);
                }) > 0
            );

            let mut home = Home::default();
            let mut room_wall = self::wall("room-wall", 10.0);
            (room_wall.x_start, room_wall.y_start) = (-5.0, -5.0);
            (room_wall.x_end, room_wall.y_end) = (405.0, -5.0);
            home.walls = vec![room_wall];
            home.rooms.push(Room {
                id: "room".into(),
                properties: Default::default(),
                points: vec![
                    glam::Vec2::ZERO,
                    glam::Vec2::new(400.0, 0.0),
                    glam::Vec2::new(400.0, 400.0),
                    glam::Vec2::new(0.0, 400.0),
                ],
                name: Some("Living room".to_owned()),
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
                ceiling_flat: false,
                level_id: None,
            });
            home.set_selected_items(vec!["room".into()]);
            let mut room = RoomDialogState::from_home(&home).unwrap();
            assert!(room.wall_sides_editable());
            assert!(
                snapshot_dialog(locale, profile, |context, strings| {
                    let _ = room.show(context, strings);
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
