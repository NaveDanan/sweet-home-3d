//! Java `RoomPanel`: the Modify rooms dialog.
//!
//! The layout follows `RoomPanel.layoutComponents`: a "Name and area" row on
//! top of the Floor, Ceiling and "Wall sides around room" panels, with the
//! "Wall sides baseboard" panel spanning both rows on the right. The wall
//! sides panels only exist when walls surround the selected rooms.

use std::collections::BTreeMap;

use eframe::egui::{self, Align, Color32, FontId, Layout, Vec2};
use sh3d_command::{
    BaseboardPaint, EditValue, NEW_WALL_BASEBOARD_HEIGHT, NEW_WALL_BASEBOARD_THICKNESS,
    RoomController, RoomModification, SurfacePaint, WallSideKind, WallSidesBaseboardModification,
};
use sh3d_core::finishes::{self, Finish, FinishMaps, Surface};
use sh3d_core::{Baseboard, ContentProperty, Home, HomeTexture};

use super::{DialogAction, MixedValue, PaintChoice, collect_home_textures, map_mixed, mixed};
use crate::dialog_theme as theme;
use crate::home_furniture_dialog::{
    FINISH_RADIO_LABEL, FinishPickRequest, FurnitureColorDialogState, FurnitureTextureDialogState,
    PickerAction, TEXTURE_SWATCH_FALLBACK, TextureCatalogRequest, color32_from_java,
    finish_swatch_texture, push_texture, show_color_picker, show_texture_picker,
    texture_swatch_color,
};
use crate::plan_dialog_localization::{
    BASEBOARD_CHOICE, BASEBOARD_CHOICE_CONTROLLER, PlanDialogLocalization, ROOM_CONTROLLER,
    ROOM_PANEL,
};
use crate::texture_images::TextureImageCache;

/// Java `RoomController.SHINY_SHININESS`.
const SHINY_SHININESS: f32 = 0.25;
const COLUMN_GAP: f32 = 4.0;
/// Java's panels are `GridBagLayout` cells whose preferred width comes from
/// their widest row; these minimums match the English dialog.
const MIN_SURFACE_COLUMN_WIDTH: f32 = 150.0;
const MIN_BASEBOARD_COLUMN_WIDTH: f32 = 200.0;
const MIN_NAME_FIELD_WIDTH: f32 = 150.0;
const MIN_SWATCH_WIDTH: f32 = 48.0;
const MIN_SPINNER_WIDTH: f32 = 70.0;
/// Left plus right inner margin of [`theme::fieldset`].
const FIELDSET_MARGIN: f32 = 24.0;
/// Radio or check box indicator plus the gap before its label.
const CONTROL_INDICATOR_WIDTH: f32 = 19.0;
/// Java's minimum length, `LengthUnit.getMinimumLength()` for centimeters.
const MINIMUM_LENGTH: f32 = 0.1;
/// Java `BaseboardChoiceComponent` caps the thickness spinner at 2 cm.
const MAXIMUM_BASEBOARD_THICKNESS: f32 = 2.0;

/// Paint of the floors, ceilings or wall sides of the edited rooms, Java's
/// nullable `RoomController.RoomPaint` with its color and texture.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoomSurfacePaint {
    /// `None` when the selection mixes paints, which leaves both radio buttons
    /// unselected. [`PaintChoice::Default`] also shows no selected radio.
    choice: Option<PaintChoice>,
    color: Option<u32>,
    texture: Option<HomeTexture>,
    finish: Option<(Finish, FinishMaps)>,
    edited: bool,
}

/// Paint of one surface as read from the home: its color, texture and finish.
type SurfacePaintSource<'a> = (
    Option<u32>,
    Option<&'a HomeTexture>,
    Option<(Finish, FinishMaps)>,
);

impl RoomSurfacePaint {
    /// Java `RoomController.updateProperties`: a common color wins over a
    /// common texture, and surfaces without any color or texture are default.
    /// A finish shared by every surface wins over its base texture.
    fn from_surfaces(surfaces: &[SurfacePaintSource<'_>]) -> Self {
        let color = surfaces
            .first()
            .and_then(|(color, _, _)| *color)
            .filter(|color| surfaces.iter().all(|(other, _, _)| *other == Some(*color)));
        let texture = surfaces
            .first()
            .and_then(|(_, texture, _)| *texture)
            .filter(|texture| {
                surfaces
                    .iter()
                    .all(|(_, other, _)| *other == Some(*texture))
            })
            .cloned();
        let finish = surfaces
            .first()
            .and_then(|(_, _, finish)| finish.clone())
            .filter(|finish| {
                surfaces
                    .iter()
                    .all(|(_, _, other)| other.as_ref() == Some(finish))
            });
        let default = surfaces
            .iter()
            .all(|(color, texture, _)| color.is_none() && texture.is_none());
        let choice = if color.is_some() {
            Some(PaintChoice::Color)
        } else if texture.is_some() && finish.is_some() {
            Some(PaintChoice::Finish)
        } else if texture.is_some() {
            Some(PaintChoice::Texture)
        } else if default {
            Some(PaintChoice::Default)
        } else {
            None
        };
        Self {
            choice,
            color,
            texture,
            finish,
            edited: false,
        }
    }

    pub fn choice(&self) -> Option<PaintChoice> {
        self.choice
    }

    pub fn is_edited(&self) -> bool {
        self.edited
    }

    pub fn select(&mut self, choice: PaintChoice) {
        self.choice = Some(choice);
        self.edited = true;
    }

    pub fn set_color(&mut self, color: u32) {
        self.color = Some(color);
        self.select(PaintChoice::Color);
    }

    pub fn set_texture(&mut self, texture: Option<HomeTexture>) {
        self.texture = texture;
        self.select(PaintChoice::Texture);
    }

    pub fn set_finish(&mut self, finish: Finish, maps: FinishMaps) {
        self.finish = Some((finish, maps));
        self.select(PaintChoice::Finish);
    }

    fn edit_value(&self) -> EditValue<SurfacePaint> {
        if !self.edited {
            return EditValue::Keep;
        }
        EditValue::Set(match self.choice {
            Some(PaintChoice::Color) => SurfacePaint::Colored(self.color),
            Some(PaintChoice::Texture) => self
                .texture
                .clone()
                .map_or(SurfacePaint::Default, SurfacePaint::Textured),
            Some(PaintChoice::Finish) => self
                .finish
                .clone()
                .map_or(SurfacePaint::Default, |(finish, maps)| {
                    SurfacePaint::Finished(finish, maps)
                }),
            Some(PaintChoice::Default) | None => SurfacePaint::Default,
        })
    }
}

fn unmixed<T>(value: T) -> MixedValue<T> {
    MixedValue {
        value,
        mixed: false,
        edited: false,
    }
}

/// Java `BaseboardChoiceController` state for the wall sides around rooms.
#[derive(Debug, Clone, PartialEq)]
struct WallSidesBaseboardState {
    visible: MixedValue<bool>,
    paint: Option<BaseboardPaint>,
    paint_edited: bool,
    color: Option<u32>,
    texture: Option<HomeTexture>,
    thickness: MixedValue<f32>,
    height: MixedValue<f32>,
    max_height: f32,
}

impl WallSidesBaseboardState {
    fn from_baseboards(baseboards: &[Option<&Baseboard>], max_height: f32) -> Self {
        let common = |value: &dyn Fn(Option<&Baseboard>) -> f32| {
            MixedValue::from_values(baseboards.iter().map(|baseboard| value(*baseboard)))
                .unwrap_or_else(|| unmixed(value(None)))
        };
        let first = baseboards.first().copied().flatten();
        let color = first.and_then(|baseboard| baseboard.color).filter(|color| {
            baseboards
                .iter()
                .all(|baseboard| baseboard.is_some_and(|baseboard| baseboard.color == Some(*color)))
        });
        let texture = first
            .and_then(|baseboard| baseboard.texture.as_ref())
            .filter(|texture| {
                baseboards.iter().all(|baseboard| {
                    baseboard.is_some_and(|baseboard| baseboard.texture.as_ref() == Some(*texture))
                })
            })
            .cloned();
        let default = baseboards.iter().all(|baseboard| {
            baseboard
                .is_none_or(|baseboard| baseboard.color.is_none() && baseboard.texture.is_none())
        });
        let paint = if color.is_some() {
            Some(BaseboardPaint::Colored)
        } else if texture.is_some() {
            Some(BaseboardPaint::Textured)
        } else if default {
            Some(BaseboardPaint::Default)
        } else {
            None
        };
        Self {
            visible: MixedValue::from_values(baseboards.iter().map(Option::is_some))
                .unwrap_or_else(|| unmixed(false)),
            paint,
            paint_edited: false,
            color,
            texture,
            thickness: common(&|baseboard| {
                baseboard.map_or(NEW_WALL_BASEBOARD_THICKNESS, |baseboard| {
                    baseboard.thickness
                })
            }),
            height: common(&|baseboard| {
                baseboard.map_or(NEW_WALL_BASEBOARD_HEIGHT, |baseboard| baseboard.height)
            }),
            max_height,
        }
    }

    /// Java disables the baseboard editors only when no side has a baseboard.
    fn editors_enabled(&self) -> bool {
        self.visible.mixed || self.visible.value
    }

    fn select(&mut self, paint: BaseboardPaint) {
        self.paint = Some(paint);
        self.paint_edited = true;
    }

    fn is_edited(&self) -> bool {
        self.visible.edited || self.paint_edited || self.thickness.edited || self.height.edited
    }

    fn modification(&self) -> WallSidesBaseboardModification {
        WallSidesBaseboardModification {
            visible: self.visible.edit_value(),
            thickness: self.thickness.edit_value(),
            height: self.height.edit_value(),
            paint: match (self.paint_edited, self.paint) {
                (true, Some(paint)) => EditValue::Set(paint),
                _ => EditValue::Keep,
            },
            color: self.color,
            texture: self.texture.clone(),
        }
    }
}

/// The surface a color or texture chooser edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaintTarget {
    Floor,
    Ceiling,
    WallSides,
    Baseboard,
}

#[derive(Debug, Clone)]
pub struct RoomDialogState {
    pub selection_count: usize,
    pub name: MixedValue<Option<String>>,
    pub area_visible: MixedValue<bool>,
    pub floor_visible: MixedValue<bool>,
    pub floor_paint: RoomSurfacePaint,
    pub floor_shiny: MixedValue<bool>,
    pub ceiling_visible: MixedValue<bool>,
    pub ceiling_paint: RoomSurfacePaint,
    pub ceiling_shiny: MixedValue<bool>,
    pub ceiling_flat: MixedValue<bool>,
    /// Java `RoomController.isPropertyEditable(WALL_SIDES_*)`: walls surround
    /// the selected rooms, so the wall sides panels are shown.
    wall_sides_editable: bool,
    /// Java `RoomController.isSplitSurroundingWallsNeeded`.
    split_surrounding_walls_needed: bool,
    pub split_surrounding_walls: bool,
    /// Java `RoomPanel.firstWallChange`: the first wall sides edit checks
    /// "Recompute walls" unless the user already toggled it.
    first_wall_change: bool,
    pub wall_sides_paint: RoomSurfacePaint,
    pub wall_sides_shiny: MixedValue<bool>,
    baseboard: WallSidesBaseboardState,
    pub available_textures: Vec<HomeTexture>,
    pub texture_catalog_labels: BTreeMap<String, String>,
    pub editable_texture_images: Vec<ContentProperty>,
    pub texture_images: TextureImageCache,
    color_dialog: Option<(PaintTarget, FurnitureColorDialogState)>,
    texture_dialog: Option<(PaintTarget, FurnitureTextureDialogState)>,
    finish_pick_request: Option<FinishPickRequest>,
    /// Surface waiting for a finish from the Materials & Finishes picker.
    finish_pick_target: Option<PaintTarget>,
    pub error: Option<String>,
    focus_requested: bool,
    /// Content height shared by the Floor, Ceiling and Wall sides panels,
    /// measured on the previous frame like Java's grid row height.
    surface_content_height: f32,
    baseboard_content_height: f32,
    baseboard_block_height: f32,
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
        let floors = selected
            .iter()
            .map(|room| {
                (
                    room.floor_color,
                    room.floor_texture.as_ref(),
                    finishes::read(*room, Surface::Floor),
                )
            })
            .collect::<Vec<_>>();
        let ceilings = selected
            .iter()
            .map(|room| {
                (
                    room.ceiling_color,
                    room.ceiling_texture.as_ref(),
                    finishes::read(*room, Surface::Ceiling),
                )
            })
            .collect::<Vec<_>>();

        let wall_sides = RoomController::selected_rooms_wall_sides(home)
            .into_iter()
            .filter_map(|wall_side| {
                home.walls
                    .iter()
                    .find(|wall| wall.id == wall_side.wall_id)
                    .map(|wall| (wall, wall_side.side))
            })
            .collect::<Vec<_>>();
        let side_paints = wall_sides
            .iter()
            .map(|(wall, side)| match side {
                WallSideKind::Left => (
                    wall.left_side_color,
                    wall.left_side_texture.as_ref(),
                    finishes::read(*wall, Surface::WallLeft),
                ),
                WallSideKind::Right => (
                    wall.right_side_color,
                    wall.right_side_texture.as_ref(),
                    finishes::read(*wall, Surface::WallRight),
                ),
            })
            .collect::<Vec<_>>();
        let side_shininess = wall_sides.iter().map(|(wall, side)| match side {
            WallSideKind::Left => wall.left_side_shininess != 0.0,
            WallSideKind::Right => wall.right_side_shininess != 0.0,
        });
        let baseboards = wall_sides
            .iter()
            .map(|(wall, side)| match side {
                WallSideKind::Left => wall.left_side_baseboard.as_ref(),
                WallSideKind::Right => wall.right_side_baseboard.as_ref(),
            })
            .collect::<Vec<_>>();
        let max_height = wall_sides
            .iter()
            .map(|(wall, _)| {
                let height = wall.height.unwrap_or(home.wall_height);
                wall.height_at_end.map_or(height, |end| height.max(end))
            })
            .fold(0.0_f32, f32::max);
        let wall_sides_editable = !wall_sides.is_empty();

        Some(Self {
            selection_count: selected.len(),
            name: mixed(&selected, |room| room.name.clone()),
            area_visible: mixed(&selected, |room| room.area_visible),
            floor_visible: mixed(&selected, |room| room.floor_visible),
            floor_paint: RoomSurfacePaint::from_surfaces(&floors),
            floor_shiny: mixed(&selected, |room| room.floor_shininess != 0.0),
            ceiling_visible: mixed(&selected, |room| room.ceiling_visible),
            ceiling_paint: RoomSurfacePaint::from_surfaces(&ceilings),
            ceiling_shiny: mixed(&selected, |room| room.ceiling_shininess != 0.0),
            ceiling_flat: mixed(&selected, |room| room.ceiling_flat),
            wall_sides_editable,
            split_surrounding_walls_needed: wall_sides_editable
                && RoomController::is_split_surrounding_walls_needed(home),
            split_surrounding_walls: false,
            first_wall_change: true,
            wall_sides_paint: if wall_sides_editable {
                RoomSurfacePaint::from_surfaces(&side_paints)
            } else {
                RoomSurfacePaint::default()
            },
            wall_sides_shiny: MixedValue::from_values(side_shininess)
                .unwrap_or_else(|| unmixed(false)),
            baseboard: WallSidesBaseboardState::from_baseboards(&baseboards, max_height),
            available_textures: collect_home_textures(home),
            texture_catalog_labels: BTreeMap::new(),
            editable_texture_images: Vec::new(),
            texture_images: TextureImageCache::default(),
            color_dialog: None,
            texture_dialog: None,
            finish_pick_request: None,
            finish_pick_target: None,
            error: None,
            focus_requested: false,
            surface_content_height: 0.0,
            baseboard_content_height: 0.0,
            baseboard_block_height: 0.0,
        })
    }

    pub fn wall_sides_editable(&self) -> bool {
        self.wall_sides_editable
    }

    pub fn split_surrounding_walls_needed(&self) -> bool {
        self.split_surrounding_walls_needed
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
            self.split_surrounding_walls,
            self.wall_sides_paint.edited,
            self.wall_sides_shiny.edited,
            self.baseboard.is_edited(),
        ]
        .into_iter()
        .any(|edited| edited)
    }

    pub fn build_modification(&self) -> Result<RoomModification, String> {
        let shininess = |shiny: &MixedValue<bool>| {
            map_mixed(shiny, |shiny| if shiny { SHINY_SHININESS } else { 0.0 })
        };
        let mut modification = RoomModification {
            name: self.name.edit_value(),
            area_visible: self.area_visible.edit_value(),
            floor_visible: self.floor_visible.edit_value(),
            floor_paint: self.floor_paint.edit_value(),
            floor_shininess: shininess(&self.floor_shiny),
            ceiling_visible: self.ceiling_visible.edit_value(),
            ceiling_paint: self.ceiling_paint.edit_value(),
            ceiling_shininess: shininess(&self.ceiling_shiny),
            ceiling_flat: self.ceiling_flat.edit_value(),
            ..RoomModification::default()
        };
        if self.wall_sides_editable {
            modification.split_surrounding_walls =
                self.split_surrounding_walls_needed && self.split_surrounding_walls;
            modification.wall_sides_paint = self.wall_sides_paint.edit_value();
            modification.wall_sides_shininess = shininess(&self.wall_sides_shiny);
            modification.wall_sides_baseboard = self.baseboard.modification();
        }
        Ok(modification)
    }

    /// Java `RoomPanel.selectSplitSurroundingWallsAtFirstChange`.
    fn wall_sides_changed(&mut self) {
        if self.first_wall_change && self.split_surrounding_walls_needed {
            self.split_surrounding_walls = true;
            self.first_wall_change = false;
        }
    }

    pub fn set_wall_sides_color(&mut self, color: u32) {
        self.wall_sides_paint.set_color(color);
        self.wall_sides_changed();
    }

    pub fn set_wall_sides_baseboard_visible(&mut self, visible: bool) {
        self.baseboard.visible.set(visible);
        self.wall_sides_changed();
    }

    pub fn take_texture_catalog_request(&mut self) -> Option<TextureCatalogRequest> {
        self.texture_dialog
            .as_mut()
            .and_then(|(_, dialog)| dialog.catalog_request.take())
    }

    fn open_finish_picker(&mut self, target: PaintTarget) {
        let (paint, label) = match target {
            PaintTarget::Floor => (&self.floor_paint, "Floor"),
            PaintTarget::Ceiling => (&self.ceiling_paint, "Ceiling"),
            PaintTarget::WallSides => (&self.wall_sides_paint, "Wall sides around room"),
            PaintTarget::Baseboard => return,
        };
        self.finish_pick_request = Some(FinishPickRequest {
            label: label.to_owned(),
            current: paint.finish.clone(),
        });
        self.finish_pick_target = Some(target);
    }

    /// Request to open the Materials & Finishes picker for a room surface.
    pub fn take_finish_pick_request(&mut self) -> Option<FinishPickRequest> {
        self.finish_pick_request.take()
    }

    pub fn finish_pick_pending(&self) -> bool {
        self.finish_pick_target.is_some()
    }

    /// Result of the Materials & Finishes picker for the requested surface.
    pub fn set_finish(&mut self, finish: Finish, maps: FinishMaps) {
        match self.finish_pick_target.take() {
            Some(PaintTarget::Floor) => self.floor_paint.set_finish(finish, maps),
            Some(PaintTarget::Ceiling) => self.ceiling_paint.set_finish(finish, maps),
            Some(PaintTarget::WallSides) => {
                self.wall_sides_paint.set_finish(finish, maps);
                self.wall_sides_changed();
            }
            Some(PaintTarget::Baseboard) | None => {}
        }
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

    fn paint(&self, target: PaintTarget) -> (Option<u32>, Option<&HomeTexture>) {
        match target {
            PaintTarget::Floor => (self.floor_paint.color, self.floor_paint.texture.as_ref()),
            PaintTarget::Ceiling => (
                self.ceiling_paint.color,
                self.ceiling_paint.texture.as_ref(),
            ),
            PaintTarget::WallSides => (
                self.wall_sides_paint.color,
                self.wall_sides_paint.texture.as_ref(),
            ),
            PaintTarget::Baseboard => (self.baseboard.color, self.baseboard.texture.as_ref()),
        }
    }

    fn open_color_dialog(&mut self, target: PaintTarget) {
        let color = self.paint(target).0.unwrap_or(0xFF_FF_FF_FF);
        self.color_dialog = Some((target, FurnitureColorDialogState::new(color)));
    }

    fn open_texture_dialog(&mut self, target: PaintTarget) {
        let texture = self.paint(target).1.cloned();
        self.texture_dialog = Some((target, FurnitureTextureDialogState::new(texture)));
    }

    fn apply_color(&mut self, target: PaintTarget, color: u32) {
        match target {
            PaintTarget::Floor => self.floor_paint.set_color(color),
            PaintTarget::Ceiling => self.ceiling_paint.set_color(color),
            PaintTarget::WallSides => self.set_wall_sides_color(color),
            PaintTarget::Baseboard => {
                self.baseboard.color = Some(color);
                self.baseboard.select(BaseboardPaint::Colored);
            }
        }
    }

    fn apply_texture(&mut self, target: PaintTarget, texture: Option<HomeTexture>) {
        match target {
            PaintTarget::Floor => self.floor_paint.set_texture(texture),
            PaintTarget::Ceiling => self.ceiling_paint.set_texture(texture),
            PaintTarget::WallSides => {
                self.wall_sides_paint.set_texture(texture);
                self.wall_sides_changed();
            }
            PaintTarget::Baseboard => {
                self.baseboard.texture = texture;
                self.baseboard.select(BaseboardPaint::Textured);
            }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> DialogAction {
        let mut action = DialogAction::None;
        let pickers_open = self.color_dialog.is_some()
            || self.texture_dialog.is_some()
            || self.finish_pick_target.is_some();
        theme::modal(egui::Id::new("modify_rooms_dialog"))
            .java_style()
            .fit_content_width()
            .show(ctx, |ui| {
                theme::apply(ui);
                if self.finish_pick_target.is_some() {
                    ui.disable();
                }
                let layout = DialogLayout::measure(ui, strings, self.wall_sides_editable);
                ui.set_width(layout.total_width + 20.0);
                if theme::title_bar(ui, strings.text(ROOM_PANEL, "room.title")) {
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
                        ui.set_width(layout.total_width);
                        self.show_panels(ui, strings, &layout);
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
                        if !pickers_open && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                            action = DialogAction::Ok;
                        }
                    });
            });
        if self.show_color_dialog(ctx, strings)
            || self.show_texture_dialog(ctx, strings)
            || self.finish_pick_target.is_some()
        {
            return DialogAction::None;
        }
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            DialogAction::Cancel
        } else {
            action
        }
    }

    fn show_panels(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        layout: &DialogLayout,
    ) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = COLUMN_GAP;
            let left = column(ui, layout.left_width, |ui| {
                self.show_name_and_area(ui, strings);
                ui.add_space(5.0);
                let min_height = self.surface_content_height;
                let mut measured = 0.0_f32;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = COLUMN_GAP;
                    column(ui, layout.surface_width, |ui| {
                        measured = measured.max(self.show_floor(ui, strings, layout, min_height));
                    });
                    column(ui, layout.surface_width, |ui| {
                        measured = measured.max(self.show_ceiling(ui, strings, layout, min_height));
                    });
                    if self.wall_sides_editable {
                        column(ui, layout.surface_width, |ui| {
                            measured =
                                measured.max(self.show_wall_sides(ui, strings, layout, min_height));
                        });
                    }
                });
                self.surface_content_height = measured;
            });
            if self.wall_sides_editable {
                let min_height = self.baseboard_content_height;
                let mut content = 0.0;
                let right = column(ui, layout.baseboard_width, |ui| {
                    content = self.show_baseboard(ui, strings, layout, min_height);
                });
                // The baseboard panel spans both rows of Java's grid, so its
                // height follows the left column on the next frame.
                self.baseboard_content_height = (content + left.height() - right.height()).max(0.0);
            }
        });
    }

    fn show_name_and_area(&mut self, ui: &mut egui::Ui, strings: &PlanDialogLocalization) {
        theme::fieldset(
            ui,
            strings.text(ROOM_PANEL, "nameAndAreaPanel.title"),
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(8.0);
                    theme::single_line_label(ui, strings.text(ROOM_PANEL, "nameLabel.text"));
                    ui.add_space(5.0);
                    let area_label = strings.text(ROOM_PANEL, "areaVisibleCheckBox.text");
                    let field_width = (ui.available_width() - 10.0 - control_width(ui, area_label))
                        .max(MIN_NAME_FIELD_WIDTH);
                    let mut text = self.name.value.clone().unwrap_or_default();
                    let response = theme::text_field(ui, field_width, &mut text);
                    if response.changed() {
                        self.name.set((!text.is_empty()).then_some(text));
                    }
                    if !self.focus_requested {
                        response.request_focus();
                        self.focus_requested = true;
                    }
                    ui.add_space(10.0);
                    nullable_checkbox(ui, &mut self.area_visible, area_label);
                });
            },
        );
    }

    fn show_floor(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        layout: &DialogLayout,
        min_height: f32,
    ) -> f32 {
        let labels = SurfaceLabels {
            title: strings.text(ROOM_PANEL, "floorPanel.title"),
            color: strings.text(ROOM_PANEL, "floorColorRadioButton.text"),
            texture: strings.text(ROOM_PANEL, "floorTextureRadioButton.text"),
            matt: strings.text(ROOM_PANEL, "floorMattRadioButton.text"),
            shiny: strings.text(ROOM_PANEL, "floorShinyRadioButton.text"),
        };
        let visible_label = strings.text(ROOM_PANEL, "floorVisibleCheckBox.text");
        let floor_visible = &mut self.floor_visible;
        let (height, events) = surface_panel(
            ui,
            &labels,
            layout.paint_label_width,
            min_height,
            &mut self.floor_paint,
            &mut self.floor_shiny,
            &mut self.texture_images,
            |ui| {
                nullable_checkbox(ui, floor_visible, visible_label);
            },
            filler,
        );
        self.handle_surface_events(PaintTarget::Floor, events);
        height
    }

    fn show_ceiling(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        layout: &DialogLayout,
        min_height: f32,
    ) -> f32 {
        let labels = SurfaceLabels {
            title: strings.text(ROOM_PANEL, "ceilingPanel.title"),
            color: strings.text(ROOM_PANEL, "ceilingColorRadioButton.text"),
            texture: strings.text(ROOM_PANEL, "ceilingTextureRadioButton.text"),
            matt: strings.text(ROOM_PANEL, "ceilingMattRadioButton.text"),
            shiny: strings.text(ROOM_PANEL, "ceilingShinyRadioButton.text"),
        };
        let visible_label = strings.text(ROOM_PANEL, "ceilingVisibleCheckBox.text");
        let flat_label = strings.text(ROOM_PANEL, "ceilingFlatCheckBox.text");
        let ceiling_visible = &mut self.ceiling_visible;
        let ceiling_flat = &mut self.ceiling_flat;
        let (height, events) = surface_panel(
            ui,
            &labels,
            layout.paint_label_width,
            min_height,
            &mut self.ceiling_paint,
            &mut self.ceiling_shiny,
            &mut self.texture_images,
            |ui| {
                nullable_checkbox(ui, ceiling_visible, visible_label);
            },
            |ui| {
                nullable_checkbox(ui, ceiling_flat, flat_label);
            },
        );
        self.handle_surface_events(PaintTarget::Ceiling, events);
        height
    }

    fn show_wall_sides(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        layout: &DialogLayout,
        min_height: f32,
    ) -> f32 {
        let labels = SurfaceLabels {
            title: strings.text(ROOM_PANEL, "wallSidesPanel.title"),
            color: strings.text(ROOM_PANEL, "wallSidesColorRadioButton.text"),
            texture: strings.text(ROOM_PANEL, "wallSidesTextureRadioButton.text"),
            matt: strings.text(ROOM_PANEL, "wallSidesMattRadioButton.text"),
            shiny: strings.text(ROOM_PANEL, "wallSidesShinyRadioButton.text"),
        };
        let split_label = strings.text(ROOM_PANEL, "splitSurroundingWallsCheckBox.text");
        let tooltip =
            plain_tooltip(strings.text(ROOM_PANEL, "splitSurroundingWallsCheckBox.tooltip"));
        let split_needed = self.split_surrounding_walls_needed;
        let split = &mut self.split_surrounding_walls;
        let first_wall_change = &mut self.first_wall_change;
        let (height, events) = surface_panel(
            ui,
            &labels,
            layout.paint_label_width,
            min_height,
            &mut self.wall_sides_paint,
            &mut self.wall_sides_shiny,
            &mut self.texture_images,
            |ui| {
                ui.add_enabled_ui(split_needed, |ui| {
                    let mut response = theme::checkbox_at(ui, *split, split_label);
                    if !tooltip.is_empty() {
                        response = response.on_hover_text(tooltip);
                    }
                    if response.clicked() {
                        *split = !*split;
                        *first_wall_change = false;
                    }
                });
            },
            filler,
        );
        if events.changed {
            self.wall_sides_changed();
        }
        self.handle_surface_events(PaintTarget::WallSides, events);
        height
    }

    fn handle_surface_events(&mut self, target: PaintTarget, events: SurfaceEvents) {
        if events.open_color {
            self.open_color_dialog(target);
        }
        if events.open_texture {
            self.open_texture_dialog(target);
        }
        if events.open_finish {
            self.open_finish_picker(target);
        }
    }

    /// Java `BaseboardChoiceComponent` inside the "Wall sides baseboard" panel.
    fn show_baseboard(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        layout: &DialogLayout,
        min_height: f32,
    ) -> f32 {
        let mut open_color = false;
        let mut open_texture = false;
        let mut visibility_changed = false;
        let block_height = self.baseboard_block_height;
        let mut measured_block = block_height;
        let baseboard = &mut self.baseboard;
        let images = &mut self.texture_images;
        let height = fieldset_with_min_height(
            ui,
            strings.text(ROOM_PANEL, "wallSidesBaseboardPanel.title"),
            min_height,
            |ui| {
                // Java centers the component in the panel, keeping a check box
                // height free below it.
                ui.add_space(
                    ((min_height - block_height - theme::CONTROL_ROW_HEIGHT) / 2.0).max(0.0),
                );
                measured_block = ui
                    .vertical(|ui| {
                        let visible_label = strings.text(BASEBOARD_CHOICE, "visibleCheckBox.text");
                        ui.horizontal(|ui| {
                            ui.add_space(
                                ((ui.available_width() - control_width(ui, visible_label)) / 2.0)
                                    .max(0.0),
                            );
                            if nullable_checkbox(ui, &mut baseboard.visible, visible_label) {
                                visibility_changed = true;
                            }
                        });
                        ui.add_space(10.0);
                        let enabled = baseboard.editors_enabled();
                        ui.add_enabled_ui(enabled, |ui| {
                            let paint = baseboard.paint.filter(|_| enabled);
                            if theme::radio(
                                ui,
                                paint == Some(BaseboardPaint::Default),
                                strings.text(BASEBOARD_CHOICE, "sameColorAsWallRadioButton.text"),
                            )
                            .clicked()
                            {
                                baseboard.select(BaseboardPaint::Default);
                            }
                            ui.add_space(5.0);
                            let color = baseboard
                                .color
                                .map_or(TEXTURE_SWATCH_FALLBACK, color32_from_java);
                            let (radio, swatch) = paint_row(
                                ui,
                                layout.baseboard_label_width,
                                paint == Some(BaseboardPaint::Colored),
                                strings.text(BASEBOARD_CHOICE, "colorRadioButton.text"),
                                |ui, width| color_swatch(ui, width, color),
                            );
                            if radio {
                                baseboard.select(BaseboardPaint::Colored);
                            }
                            open_color = swatch;
                            ui.add_space(2.0);
                            let texture = baseboard.texture.clone();
                            let (radio, swatch) = paint_row(
                                ui,
                                layout.baseboard_label_width,
                                paint == Some(BaseboardPaint::Textured),
                                strings.text(BASEBOARD_CHOICE, "textureRadioButton.text"),
                                |ui, width| texture_swatch(ui, width, texture.as_ref(), images),
                            );
                            if radio {
                                baseboard.select(BaseboardPaint::Textured);
                            }
                            open_texture = swatch;
                            separator(ui);
                            let max_height = baseboard.max_height.max(MINIMUM_LENGTH);
                            length_row(
                                ui,
                                strings,
                                layout.baseboard_label_width,
                                strings.text(BASEBOARD_CHOICE, "heightLabel.text"),
                                &mut baseboard.height,
                                MINIMUM_LENGTH..=max_height,
                            );
                            ui.add_space(5.0);
                            let max_thickness =
                                MAXIMUM_BASEBOARD_THICKNESS.max(baseboard.thickness.value);
                            length_row(
                                ui,
                                strings,
                                layout.baseboard_label_width,
                                strings.text(BASEBOARD_CHOICE, "thicknessLabel.text"),
                                &mut baseboard.thickness,
                                MINIMUM_LENGTH..=max_thickness,
                            );
                        });
                    })
                    .response
                    .rect
                    .height();
            },
        );
        self.baseboard_block_height = measured_block;
        if visibility_changed {
            self.wall_sides_changed();
        }
        if open_color {
            self.open_color_dialog(PaintTarget::Baseboard);
        }
        if open_texture {
            self.open_texture_dialog(PaintTarget::Baseboard);
        }
        height.max(min_height)
    }

    fn show_color_dialog(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> bool {
        let Some((target, mut dialog)) = self.color_dialog.take() else {
            return false;
        };
        let (id, title) = match target {
            PaintTarget::Floor => (
                "room_floor_color_dialog",
                strings.text(ROOM_PANEL, "floorColorDialog.title"),
            ),
            PaintTarget::Ceiling => (
                "room_ceiling_color_dialog",
                strings.text(ROOM_PANEL, "ceilingColorDialog.title"),
            ),
            PaintTarget::WallSides => (
                "room_wall_sides_color_dialog",
                strings.text(ROOM_PANEL, "wallSidesColorDialog.title"),
            ),
            PaintTarget::Baseboard => (
                "room_baseboard_color_dialog",
                strings.text(BASEBOARD_CHOICE, "colorDialog.title"),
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
            PaintTarget::Floor => (
                "room_floor_texture_dialog",
                strings.text(ROOM_CONTROLLER, "floorTextureTitle"),
            ),
            PaintTarget::Ceiling => (
                "room_ceiling_texture_dialog",
                strings.text(ROOM_CONTROLLER, "ceilingTextureTitle"),
            ),
            PaintTarget::WallSides => (
                "room_wall_sides_texture_dialog",
                strings.text(ROOM_CONTROLLER, "wallSidesTextureTitle"),
            ),
            PaintTarget::Baseboard => (
                "room_baseboard_texture_dialog",
                strings.text(BASEBOARD_CHOICE_CONTROLLER, "baseboardTextureTitle"),
            ),
        };
        // Moved out so the available texture list can stay borrowed beside it.
        let mut images = std::mem::take(&mut self.texture_images);
        let action = show_texture_picker(
            ctx,
            id,
            title,
            &mut dialog,
            &self.available_textures,
            &self.texture_catalog_labels,
            &self.editable_texture_images,
            &mut images,
            strings,
        );
        self.texture_images = images;
        match action {
            PickerAction::Ok => self.apply_texture(target, dialog.selected),
            PickerAction::Cancel => {}
            PickerAction::None => self.texture_dialog = Some((target, dialog)),
        }
        true
    }
}

/// Column widths derived from the localized labels, like the preferred sizes
/// Java's `GridBagLayout` computes.
struct DialogLayout {
    total_width: f32,
    left_width: f32,
    surface_width: f32,
    baseboard_width: f32,
    paint_label_width: f32,
    baseboard_label_width: f32,
}

impl DialogLayout {
    fn measure(ui: &egui::Ui, strings: &PlanDialogLocalization, wall_sides: bool) -> Self {
        let text = |key: &str| strings.text(ROOM_PANEL, key);
        let control = |label: &str| control_width(ui, label);
        let paint_label_width = [
            "floorColorRadioButton.text",
            "floorTextureRadioButton.text",
            "ceilingColorRadioButton.text",
            "ceilingTextureRadioButton.text",
            "wallSidesColorRadioButton.text",
            "wallSidesTextureRadioButton.text",
        ]
        .into_iter()
        .map(|key| control(text(key)))
        .chain(std::iter::once(control(FINISH_RADIO_LABEL)))
        .fold(0.0, f32::max)
            + 5.0;
        let mut surface_inner = paint_label_width + MIN_SWATCH_WIDTH;
        let mut controls = vec![
            "floorVisibleCheckBox.text",
            "floorMattRadioButton.text",
            "floorShinyRadioButton.text",
            "ceilingVisibleCheckBox.text",
            "ceilingFlatCheckBox.text",
            "ceilingMattRadioButton.text",
            "ceilingShinyRadioButton.text",
        ];
        if wall_sides {
            controls.extend([
                "splitSurroundingWallsCheckBox.text",
                "wallSidesMattRadioButton.text",
                "wallSidesShinyRadioButton.text",
            ]);
        }
        for key in controls {
            surface_inner = surface_inner.max(control(text(key)));
        }
        let columns = if wall_sides { 3.0 } else { 2.0 };
        let mut surface_width = (surface_inner + FIELDSET_MARGIN).max(MIN_SURFACE_COLUMN_WIDTH);
        let name_width = FIELDSET_MARGIN
            + 8.0
            + text_width(ui, text("nameLabel.text"))
            + 5.0
            + MIN_NAME_FIELD_WIDTH
            + 10.0
            + control(text("areaVisibleCheckBox.text"));
        let gaps = COLUMN_GAP * (columns - 1.0);
        surface_width = surface_width.max((name_width - gaps) / columns);
        let left_width = surface_width * columns + gaps;

        let baseboard = |key: &str| strings.text(BASEBOARD_CHOICE, key);
        let baseboard_label_width = [
            control(baseboard("colorRadioButton.text")),
            control(baseboard("textureRadioButton.text")),
            text_width(ui, baseboard("heightLabel.text")),
            text_width(ui, baseboard("thicknessLabel.text")),
        ]
        .into_iter()
        .fold(0.0, f32::max)
            + 5.0;
        let baseboard_inner = [
            control(baseboard("visibleCheckBox.text")),
            control(baseboard("sameColorAsWallRadioButton.text")),
            baseboard_label_width + MIN_SPINNER_WIDTH,
        ]
        .into_iter()
        .fold(0.0, f32::max);
        let baseboard_width = if wall_sides {
            (baseboard_inner + FIELDSET_MARGIN).max(MIN_BASEBOARD_COLUMN_WIDTH)
        } else {
            0.0
        };
        Self {
            total_width: left_width
                + if wall_sides {
                    COLUMN_GAP + baseboard_width
                } else {
                    0.0
                },
            left_width,
            surface_width,
            baseboard_width,
            paint_label_width,
            baseboard_label_width,
        }
    }
}

struct SurfaceLabels<'a> {
    title: &'a str,
    color: &'a str,
    texture: &'a str,
    matt: &'a str,
    shiny: &'a str,
}

#[derive(Debug, Default, Clone, Copy)]
struct SurfaceEvents {
    open_color: bool,
    open_texture: bool,
    open_finish: bool,
    /// The paint or shininess radio buttons were clicked.
    changed: bool,
}

/// Java `RoomPanel.createVerticalTitledPanel`: a check box, the color and
/// texture rows, the 3D texture row, an optional extra row, a separator and
/// the shininess radios.
#[allow(clippy::too_many_arguments)]
fn surface_panel(
    ui: &mut egui::Ui,
    labels: &SurfaceLabels<'_>,
    label_width: f32,
    min_height: f32,
    paint: &mut RoomSurfacePaint,
    shiny: &mut MixedValue<bool>,
    images: &mut TextureImageCache,
    top: impl FnOnce(&mut egui::Ui),
    extra: impl FnOnce(&mut egui::Ui),
) -> (f32, SurfaceEvents) {
    let mut events = SurfaceEvents::default();
    let height = fieldset_with_min_height(ui, labels.title, min_height, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        top(ui);
        let color = paint
            .color
            .map_or(TEXTURE_SWATCH_FALLBACK, color32_from_java);
        let (radio, swatch) = paint_row(
            ui,
            label_width,
            paint.choice == Some(PaintChoice::Color),
            labels.color,
            |ui, width| color_swatch(ui, width, color),
        );
        if radio {
            paint.select(PaintChoice::Color);
            events.changed = true;
        }
        events.open_color = swatch;
        let texture = paint.texture.clone();
        let (radio, swatch) = paint_row(
            ui,
            label_width,
            paint.choice == Some(PaintChoice::Texture),
            labels.texture,
            |ui, width| texture_swatch(ui, width, texture.as_ref(), images),
        );
        if radio {
            paint.select(PaintChoice::Texture);
            events.changed = true;
        }
        events.open_texture = swatch;
        let finish_texture = finish_swatch_texture(paint.finish.as_ref());
        let (radio, swatch) = paint_row(
            ui,
            label_width,
            paint.choice == Some(PaintChoice::Finish),
            FINISH_RADIO_LABEL,
            |ui, width| texture_swatch(ui, width, finish_texture.as_ref(), images),
        );
        if radio {
            paint.select(PaintChoice::Finish);
            events.changed = true;
        }
        events.open_finish = swatch;
        extra(ui);
        separator(ui);
        let shininess = (!shiny.mixed).then_some(shiny.value);
        if theme::radio(ui, shininess == Some(false), labels.matt).clicked() {
            shiny.set(false);
            events.changed = true;
        }
        if theme::radio(ui, shininess == Some(true), labels.shiny).clicked() {
            shiny.set(true);
            events.changed = true;
        }
    });
    (height, events)
}

/// One radio button with its swatch button filling the rest of the row, the
/// two-column grid of Java's paint panels. Returns whether the radio button
/// and the swatch were clicked.
fn paint_row(
    ui: &mut egui::Ui,
    label_width: f32,
    selected: bool,
    label: &str,
    swatch: impl FnOnce(&mut egui::Ui, f32) -> bool,
) -> (bool, bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let radio = theme::radio(ui, selected, label);
        ui.add_space((label_width - radio.rect.width()).max(5.0));
        let width = ui.available_width().max(MIN_SWATCH_WIDTH);
        (radio.clicked(), swatch(ui, width))
    })
    .inner
}

fn color_swatch(ui: &mut egui::Ui, width: f32, color: Color32) -> bool {
    theme::color_preview_sized(ui, width, color, Vec2::new(24.0, 9.0)).clicked()
}

fn texture_swatch(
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

fn length_row(
    ui: &mut egui::Ui,
    strings: &PlanDialogLocalization,
    label_width: f32,
    label: &str,
    value: &mut MixedValue<f32>,
    range_cm: std::ops::RangeInclusive<f32>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let label = theme::single_line_label(ui, label);
        ui.add_space((label_width - label.rect.width()).max(5.0));
        let mut display = strings.centimeter_to_unit(value.value);
        let width = ui.available_width().max(MIN_SPINNER_WIDTH);
        if theme::spinner_decimals_nullable(
            ui,
            width,
            &mut display,
            strings.centimeter_to_unit(*range_cm.start())
                ..=strings.centimeter_to_unit(*range_cm.end()),
            strings.length_step(),
            Some(strings.length_max_decimals()),
            value.mixed,
        )
        .changed()
        {
            value.set(strings.unit_to_centimeter(display));
        }
    });
}

/// A Java tri-state check box: an indeterminate click selects it. Returns
/// whether it was clicked.
pub(super) fn nullable_checkbox(
    ui: &mut egui::Ui,
    value: &mut MixedValue<bool>,
    label: &str,
) -> bool {
    let clicked =
        theme::checkbox_nullable_at(ui, (!value.mixed).then_some(value.value), label).clicked();
    if clicked {
        let checked = value.mixed || !value.value;
        value.set(checked);
    }
    clicked
}

/// The empty row Java adds to keep the separators of the three panels aligned
/// with the Ceiling panel's "Flat ceiling only" check box.
fn filler(ui: &mut egui::Ui) {
    ui.allocate_exact_size(
        Vec2::new(ui.available_width(), theme::CONTROL_ROW_HEIGHT),
        egui::Sense::hover(),
    );
}

/// Java `JSeparator` between the paint and shininess groups.
pub(super) fn separator(ui: &mut egui::Ui) {
    ui.add_space(3.0);
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 2.0), egui::Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.top() + 0.5,
        egui::Stroke::new(1.0, theme::palette().fieldset_border),
    );
    ui.painter().hline(
        rect.x_range(),
        rect.top() + 1.5,
        egui::Stroke::new(1.0, Color32::WHITE),
    );
    ui.add_space(3.0);
}

/// [`theme::fieldset`] whose content is at least `min_height` tall. Returns
/// the natural content height so sibling panels can share the tallest one.
fn fieldset_with_min_height(
    ui: &mut egui::Ui,
    legend: &str,
    min_height: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> f32 {
    theme::fieldset(ui, legend, |ui| {
        if min_height > 0.0 {
            ui.set_min_height(min_height);
        }
        ui.vertical(add_contents).response.rect.height()
    })
}

fn column(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        add(ui);
    })
    .response
    .rect
}

pub(super) fn text_width(ui: &egui::Ui, text: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(
            text.to_owned(),
            FontId::proportional(theme::FONT_SIZE),
            theme::palette().label_text,
        )
        .size()
        .x
}

/// Width of a radio button or check box with `label`.
pub(super) fn control_width(ui: &egui::Ui, label: &str) -> f32 {
    CONTROL_INDICATOR_WIDTH + text_width(ui, label)
}

/// Java tool tips are HTML; egui shows plain text.
fn plain_tooltip(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            rest = &rest[start..];
            break;
        };
        let tag = rest[start + 1..start + end].trim().to_ascii_lowercase();
        if tag.starts_with("br") || tag == "p" || tag == "/p" {
            text.push('\n');
        }
        rest = &rest[start + end + 1..];
    }
    text.push_str(rest);
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{Room, Wall};

    fn wall(id: &str, start: (f32, f32), end: (f32, f32)) -> Wall {
        Wall {
            id: id.into(),
            properties: Default::default(),
            x_start: start.0,
            y_start: start.1,
            x_end: end.0,
            y_end: end.1,
            thickness: 10.0,
            height: Some(250.0),
            height_at_end: None,
            arc_extent: None,
            level_id: None,
            wall_at_start_id: None,
            wall_at_end_id: None,
            left_side_color: None,
            left_side_texture: None,
            left_side_shininess: 0.0,
            left_side_baseboard: None,
            right_side_color: Some(0xFF_11_22_33),
            right_side_texture: None,
            right_side_shininess: 0.25,
            right_side_baseboard: None,
            symmetric: true,
            pattern: None,
            top_color: None,
        }
    }

    fn room() -> Room {
        Room {
            id: "room".into(),
            properties: Default::default(),
            points: vec![
                glam::Vec2::ZERO,
                glam::Vec2::new(400.0, 0.0),
                glam::Vec2::new(400.0, 400.0),
                glam::Vec2::new(0.0, 400.0),
            ],
            name: Some("Kitchen".to_owned()),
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
            floor_color: Some(0xFF_80_80_80),
            floor_texture: None,
            floor_shininess: 0.0,
            ceiling_visible: true,
            ceiling_color: None,
            ceiling_texture: None,
            ceiling_shininess: 0.0,
            ceiling_flat: false,
            level_id: None,
        }
    }

    fn home_with_walls(walls: Vec<Wall>) -> Home {
        let mut home = Home::default();
        home.walls = walls;
        home.rooms.push(room());
        home.set_selected_items(vec!["room".into()]);
        home
    }

    #[test]
    fn rooms_without_surrounding_walls_hide_wall_sides_panels() {
        let state = RoomDialogState::from_home(&home_with_walls(Vec::new())).unwrap();
        assert!(!state.wall_sides_editable());
        assert_eq!(state.floor_paint.choice(), Some(PaintChoice::Color));
        assert_eq!(state.ceiling_paint.choice(), Some(PaintChoice::Default));
        assert!(!state.has_changes());
        assert_eq!(
            state.build_modification().unwrap().wall_sides_paint,
            EditValue::Keep
        );
    }

    #[test]
    fn surrounding_wall_sides_seed_paint_shininess_and_baseboard() {
        let home = home_with_walls(vec![
            wall("top", (-5.0, -5.0), (405.0, -5.0)),
            wall("right", (405.0, -5.0), (405.0, 405.0)),
        ]);
        let state = RoomDialogState::from_home(&home).unwrap();
        assert!(state.wall_sides_editable());
        assert!(!state.split_surrounding_walls_needed());
        assert_eq!(state.wall_sides_paint.choice(), Some(PaintChoice::Color));
        assert_eq!(state.wall_sides_paint.color, Some(0xFF_11_22_33));
        assert!(!state.wall_sides_shiny.mixed && state.wall_sides_shiny.value);
        assert!(!state.baseboard.visible.mixed && !state.baseboard.visible.value);
        assert!(!state.baseboard.editors_enabled());
        assert_eq!(
            state.baseboard.thickness.value,
            NEW_WALL_BASEBOARD_THICKNESS
        );
        assert_eq!(state.baseboard.height.value, NEW_WALL_BASEBOARD_HEIGHT);
        assert_eq!(state.baseboard.max_height, 250.0);
        assert_eq!(state.baseboard.paint, Some(BaseboardPaint::Default));
    }

    #[test]
    fn first_wall_sides_change_checks_recompute_walls_when_needed() {
        let home = home_with_walls(vec![
            wall("top", (-5.0, -5.0), (805.0, -5.0)),
            wall("right", (405.0, -5.0), (405.0, 405.0)),
        ]);
        let mut state = RoomDialogState::from_home(&home).unwrap();
        assert!(state.split_surrounding_walls_needed());
        assert!(!state.split_surrounding_walls);
        state.set_wall_sides_color(0xFF_00_00_FF);
        assert!(state.split_surrounding_walls);
        let modification = state.build_modification().unwrap();
        assert!(modification.split_surrounding_walls);
        assert_eq!(
            modification.wall_sides_paint,
            EditValue::Set(SurfacePaint::Colored(Some(0xFF_00_00_FF)))
        );

        // Once the user toggled the check box, later edits leave it alone.
        let mut state = RoomDialogState::from_home(&home).unwrap();
        state.first_wall_change = false;
        state.set_wall_sides_baseboard_visible(true);
        assert!(!state.split_surrounding_walls);
        assert_eq!(
            state
                .build_modification()
                .unwrap()
                .wall_sides_baseboard
                .visible,
            EditValue::Set(true)
        );
    }

    #[test]
    fn baseboard_color_choice_builds_colored_baseboard_edit() {
        let home = home_with_walls(vec![wall("top", (-5.0, -5.0), (405.0, -5.0))]);
        let mut state = RoomDialogState::from_home(&home).unwrap();
        state.set_wall_sides_baseboard_visible(true);
        state.apply_color(PaintTarget::Baseboard, 0xFF_AB_CD_EF);
        state.baseboard.height.set(10.0);
        let baseboard = state.build_modification().unwrap().wall_sides_baseboard;
        assert_eq!(baseboard.paint, EditValue::Set(BaseboardPaint::Colored));
        assert_eq!(baseboard.color, Some(0xFF_AB_CD_EF));
        assert_eq!(baseboard.height, EditValue::Set(10.0));
        assert_eq!(baseboard.thickness, EditValue::Keep);
    }

    #[test]
    fn shiny_radio_uses_java_shininess() {
        let mut state = RoomDialogState::from_home(&home_with_walls(Vec::new())).unwrap();
        state.floor_shiny.set(true);
        assert_eq!(
            state.build_modification().unwrap().floor_shininess,
            EditValue::Set(SHINY_SHININESS)
        );
    }

    #[test]
    fn html_tooltips_become_plain_text() {
        assert_eq!(
            plain_tooltip("<html>Split walls<br>around rooms</html>"),
            "Split walls\naround rooms"
        );
    }
}
