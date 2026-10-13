//! Swing's `JColorChooser`, as Sweet Home 3D shows it behind the "Color..."
//! buttons of the furniture, wall, room and material dialogs.
//!
//! Java stacks five chooser panels in a `JTabbedPane`: a swatch palette plus
//! the HSV, HSL, RGB and CMYK panels, each pairing a two-dimensional spectrum
//! with a one-dimensional strip for the axis the radio buttons select.

use eframe::egui;
use egui::{Align, Color32, CornerRadius, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::dialog_theme as theme;

/// Tabs of Swing's chooser, in Java's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorChooserTab {
    #[default]
    Palettes,
    Hsv,
    Hsl,
    Rgb,
    Cmyk,
}

impl ColorChooserTab {
    const ALL: [Self; 5] = [Self::Palettes, Self::Hsv, Self::Hsl, Self::Rgb, Self::Cmyk];

    fn title(self) -> &'static str {
        match self {
            Self::Palettes => "Palettes",
            Self::Hsv => "HSV",
            Self::Hsl => "HSL",
            Self::Rgb => "RGB",
            Self::Cmyk => "CMYK",
        }
    }
}

/// Outcome of one frame of the chooser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorChooserAction {
    None,
    Ok,
    Cancel,
}

const SPECTRUM_SIZE: Vec2 = Vec2::new(200.0, 200.0);
const STRIP_WIDTH: f32 = 22.0;
const PALETTE_GRAY_WIDTH: f32 = 17.0;
const PALETTE_SPECTRUM: Vec2 = Vec2::new(256.0, 180.0);
const SPINNER_WIDTH: f32 = 68.0;
const AXIS_LABEL_WIDTH: f32 = 65.0;
const BUTTON_WIDTH: f32 = 76.0;

/// Live state of one open chooser.
#[derive(Debug, Clone)]
pub struct ColorChooserState {
    /// Colour being edited, as Java's opaque `0xAARRGGBB`.
    pub color: u32,
    /// Colour the dialog opened with, shown beside the new one and restored by
    /// the "Reset" button, exactly like Swing's preview panel.
    initial: u32,
    tab: ColorChooserTab,
    /// Axis each spectrum panel drives with its strip, as a radio index.
    axes: [usize; 4],
    hex: String,
    code: String,
    /// Hue is undefined for greys, so it is remembered rather than recomputed,
    /// which keeps the strip marker from snapping back to red.
    hue: f32,
    hsv_components: [f32; 3],
    hsl_components: [f32; 3],
    cmyk_components: [f32; 4],
    picking_screen: bool,
    pick_released: bool,
    shown: bool,
}

impl ColorChooserState {
    pub fn new(color: u32) -> Self {
        let [red, green, blue] = channels(color);
        Self {
            color,
            initial: color,
            tab: ColorChooserTab::default(),
            axes: [0; 4],
            hex: format!("#{:06X}", color & 0x00ff_ffff),
            code: format!("{:06X}", color & 0x00ff_ffff),
            hue: rgb_to_hsv(red, green, blue)[0],
            hsv_components: rgb_to_hsv(red, green, blue),
            hsl_components: rgb_to_hsl(red, green, blue),
            cmyk_components: rgb_to_cmyk(red, green, blue),
            picking_screen: false,
            pick_released: false,
            shown: false,
        }
    }

    fn axis(&self, tab: ColorChooserTab) -> usize {
        self.axes[axis_slot(tab)]
    }

    fn set_axis(&mut self, tab: ColorChooserTab, index: usize) {
        self.axes[axis_slot(tab)] = index;
    }

    fn set_rgb(&mut self, red: f32, green: f32, blue: f32) {
        self.color = pack(red, green, blue);
        self.hex = format!("#{:06X}", self.color & 0x00ff_ffff);
        self.code = format!("{:06X}", self.color & 0x00ff_ffff);
        let [red, green, blue] = self.rgb();
        self.hsv_components = rgb_to_hsv(red, green, blue);
        self.hsl_components = rgb_to_hsl(red, green, blue);
        self.cmyk_components = rgb_to_cmyk(red, green, blue);
        if self.hsv_components[1] > f32::EPSILON {
            self.hue = self.hsv_components[0];
        } else {
            self.hsv_components[0] = self.hue;
            self.hsl_components[0] = self.hue;
        }
    }

    fn set_hsv(&mut self, hue: f32, saturation: f32, value: f32) {
        self.hue = hue.rem_euclid(360.0);
        let [red, green, blue] = hsv_to_rgb(hue, saturation, value);
        self.set_rgb(red, green, blue);
        self.hsv_components = [hue, saturation, value];
    }

    fn set_hsl(&mut self, hue: f32, saturation: f32, lightness: f32) {
        self.hue = hue.rem_euclid(360.0);
        let [red, green, blue] = hsl_to_rgb(hue, saturation, lightness);
        self.set_rgb(red, green, blue);
        self.hsl_components = [hue, saturation, lightness];
    }

    fn set_cmyk(&mut self, cyan: f32, magenta: f32, yellow: f32, black: f32) {
        let [red, green, blue] = cmyk_to_rgb(cyan, magenta, yellow, black);
        self.set_rgb(red, green, blue);
        self.cmyk_components = [cyan, magenta, yellow, black];
    }

    fn reset(&mut self) {
        let [red, green, blue] = channels(self.initial);
        self.set_rgb(red, green, blue);
    }

    fn rgb(&self) -> [f32; 3] {
        channels(self.color)
    }

    /// HSV of the current colour, keeping the remembered hue for greys.
    fn hsv(&self) -> [f32; 3] {
        self.hsv_components
    }

    fn hsl(&self) -> [f32; 3] {
        self.hsl_components
    }

    fn cmyk(&self) -> [f32; 4] {
        self.cmyk_components
    }
}

fn axis_slot(tab: ColorChooserTab) -> usize {
    match tab {
        ColorChooserTab::Hsv => 0,
        ColorChooserTab::Hsl => 1,
        ColorChooserTab::Rgb => 2,
        _ => 3,
    }
}

/// Draws the whole chooser body: tab bar, active panel and the centred
/// OK / Cancel / Reset footer Java shows under it.
pub fn show(
    ui: &mut egui::Ui,
    state: &mut ColorChooserState,
    ok: &str,
    cancel: &str,
) -> ColorChooserAction {
    let tab_key = egui::Id::new("color_chooser_last_tab");
    if !state.shown {
        state.tab = ui
            .ctx()
            .data(|data| data.get_temp::<ColorChooserTab>(tab_key))
            .unwrap_or_default();
        state.shown = true;
    }
    if state.picking_screen {
        sample_screen_color(ui, state);
    }
    let mut action = ColorChooserAction::None;
    let mut tab = state.tab;
    tab_bar(ui, &mut tab);
    state.tab = tab;
    ui.ctx().data_mut(|data| data.insert_temp(tab_key, tab));
    ui.add_space(18.0);
    // A floor on the height keeps the dialog from resizing as tabs are
    // switched, the way a `JTabbedPane` sizes itself to its largest page.
    ui.allocate_ui(Vec2::new(ui.available_width(), 0.0), |ui| {
        ui.set_min_height(216.0);
        match state.tab {
            ColorChooserTab::Palettes => show_palettes(ui, state),
            ColorChooserTab::Hsv => show_hsv(ui, state),
            ColorChooserTab::Hsl => show_hsl(ui, state),
            ColorChooserTab::Rgb => show_rgb(ui, state),
            ColorChooserTab::Cmyk => show_cmyk(ui, state),
        }
    });
    let recent_key = egui::Id::new("furniture_recent_colors");
    let mut recent = ui
        .ctx()
        .data(|data| data.get_temp::<Vec<u32>>(recent_key))
        .unwrap_or_default();
    theme::fieldset(ui, "Recent colors", |ui| {
        ui.set_min_height(18.0);
        ui.horizontal(|ui| {
            let width = recent.len() as f32 * 22.0;
            ui.add_space(((ui.available_width() - width) * 0.5).max(0.0));
            ui.spacing_mut().item_spacing.x = 2.0;
            for &color in &recent {
                let (rect, response) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                ui.painter().rect_filled(
                    rect,
                    0.0,
                    Color32::from_rgb((color >> 16) as u8, (color >> 8) as u8, color as u8),
                );
                outline(ui.painter(), rect);
                if response.clicked() {
                    let [r, g, b] = channels(color);
                    state.set_rgb(r, g, b);
                }
                if response.double_clicked() {
                    action = ColorChooserAction::Ok;
                }
            }
        });
    });
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        let row = BUTTON_WIDTH * 3.0 + ui.spacing().item_spacing.x * 2.0;
        ui.add_space(((ui.available_width() - row) * 0.5).max(0.0));
        if theme::primary_button_sized(ui, BUTTON_WIDTH, ok).clicked()
            || action == ColorChooserAction::Ok
            || ui.input(|input| input.key_pressed(egui::Key::Enter))
        {
            recent.retain(|color| *color != state.color);
            recent.insert(0, state.color);
            recent.truncate(25);
            ui.ctx()
                .data_mut(|data| data.insert_temp(recent_key, recent));
            crate::picker_history::changed(ui.ctx());
            action = ColorChooserAction::Ok;
        }
        if theme::button_sized(ui, BUTTON_WIDTH, cancel).clicked() {
            action = ColorChooserAction::Cancel;
        }
        if theme::button_sized(ui, BUTTON_WIDTH, "Reset").clicked() {
            state.reset();
        }
    });
    action
}

fn tab_bar(ui: &mut egui::Ui, selected: &mut ColorChooserTab) {
    let row = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for tab in ColorChooserTab::ALL {
                if tab_item(ui, tab.title(), *selected == tab).clicked() {
                    *selected = tab;
                }
            }
        })
        .response
        .rect;
    ui.painter().hline(
        ui.max_rect().x_range(),
        row.bottom(),
        Stroke::new(1.0, theme::palette().fieldset_border),
    );
}

/// The running Java look and feel marks the selected tab with a blue underline.
fn tab_item(ui: &mut egui::Ui, text: &str, selected: bool) -> egui::Response {
    let palette = theme::palette();
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        egui::FontId::proportional(theme::FONT_SIZE),
        palette.text,
    );
    let size = Vec2::new(galley.size().x + 16.0, galley.size().y + 9.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    if selected {
        painter.hline(
            rect.x_range(),
            rect.bottom(),
            Stroke::new(2.0, palette.accent),
        );
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(2), palette.button_hovered);
    }
    let origin = rect.center() - galley.size() * 0.5;
    painter.galley(origin, galley, palette.text);
    response
}

fn show_palettes(ui: &mut egui::Ui, state: &mut ColorChooserState) {
    ui.add_space(10.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.add_space(((ui.available_width() - 426.0) * 0.5).max(0.0));
        let width = PALETTE_GRAY_WIDTH + PALETTE_SPECTRUM.x + 4.0;
        let (outer, _) =
            ui.allocate_exact_size(Vec2::new(width, PALETTE_SPECTRUM.y), Sense::hover());

        let grays =
            Rect::from_min_size(outer.min, Vec2::new(PALETTE_GRAY_WIDTH, PALETTE_SPECTRUM.y));
        let spectrum = Rect::from_min_size(
            Pos2::new(grays.right() + 4.0, grays.top()),
            PALETTE_SPECTRUM,
        );

        vertical_gradient(ui.painter(), grays, &[Color32::BLACK, Color32::WHITE]);
        outline(ui.painter(), grays);
        if let Some(picked) = drag_pick(ui, grays, 1) {
            let level = picked.y * 255.0;
            state.set_rgb(level, level, level);
        }

        horizontal_gradient(ui.painter(), spectrum, &HUE_WHEEL);
        vertical_gradient(
            ui.painter(),
            spectrum,
            &[Color32::BLACK, Color32::TRANSPARENT, Color32::WHITE],
        );
        outline(ui.painter(), spectrum);
        if let Some(picked) = drag_pick(ui, spectrum, 2) {
            // The spectrum shades to black at the top and white at the bottom,
            // so its vertical axis drives HSV value then saturation.
            let hue = picked.x * 360.0;
            let (saturation, value) = if picked.y < 0.5 {
                (1.0, picked.y * 2.0)
            } else {
                (1.0 - (picked.y - 0.5) * 2.0, 1.0)
            };
            state.set_hsv(hue, saturation, value);
        }

        ui.vertical(|ui| {
            ui.set_width(136.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                theme::label_sized(ui, 36.0, "Color:");
                split_preview(ui, state.initial, state.color);
                if eyedropper(ui) {
                    state.picking_screen = true;
                    state.pick_released = false;
                }
            });
            ui.vertical(|ui| {
                theme::label(ui, "RGB (#RRGGBB):");
                ui.add_space(3.0);
                let width = ui.available_width().max(90.0);
                let mut hex = state.hex.clone();
                if theme::text_field(ui, width, &mut hex).changed() {
                    if let Some(color) = parse_hex(&hex) {
                        let [red, green, blue] = channels(color);
                        state.set_rgb(red, green, blue);
                    }
                    state.hex = hex;
                }
            });
            ui.vertical(|ui| {
                theme::label(ui, "RAL color:");
                ui.add_space(3.0);
                palette_combo(ui, state, "RAL_COLORS");
            });
            ui.vertical(|ui| {
                theme::label(ui, "Creative commons:");
                ui.add_space(3.0);
                palette_combo(ui, state, "CREATIVE_COMMONS_COLORS");
            });
        });
    });
}

fn show_hsv(ui: &mut egui::Ui, state: &mut ColorChooserState) {
    let [hue, saturation, value] = state.hsv();
    let axis = state.axis(ColorChooserTab::Hsv);
    spectrum_layout(
        ui,
        state,
        move |painter, rect| match axis {
            0 => {
                painter.rect_filled(rect, CornerRadius::ZERO, hsv_color(hue, 1.0, 1.0));
                horizontal_gradient(painter, rect, &[Color32::WHITE, Color32::TRANSPARENT]);
                vertical_gradient(painter, rect, &[Color32::TRANSPARENT, Color32::BLACK]);
                (saturation, 1.0 - value)
            }
            1 => {
                horizontal_gradient(painter, rect, &HUE_WHEEL);
                vertical_gradient(painter, rect, &[Color32::TRANSPARENT, Color32::BLACK]);
                (hue / 360.0, 1.0 - value)
            }
            _ => {
                horizontal_gradient(painter, rect, &HUE_WHEEL);
                vertical_gradient(painter, rect, &[Color32::TRANSPARENT, Color32::WHITE]);
                (hue / 360.0, 1.0 - saturation)
            }
        },
        move |painter, rect| match axis {
            0 => vertical_gradient(painter, rect, &HUE_STRIP),
            1 => vertical_gradient(
                painter,
                rect,
                &[hsv_color(hue, 1.0, value), hsv_color(hue, 0.0, value)],
            ),
            _ => vertical_gradient(
                painter,
                rect,
                &[hsv_color(hue, saturation, 1.0), Color32::BLACK],
            ),
        },
        match axis {
            0 => hue / 360.0,
            1 => 1.0 - saturation,
            _ => 1.0 - value,
        },
        move |state, x, y| match axis {
            0 => state.set_hsv(hue, x, 1.0 - y),
            1 => state.set_hsv(x * 360.0, saturation, 1.0 - y),
            _ => state.set_hsv(x * 360.0, 1.0 - y, value),
        },
        move |state, position| match axis {
            0 => state.set_hsv(position * 360.0, saturation, value),
            1 => state.set_hsv(hue, 1.0 - position, value),
            _ => state.set_hsv(hue, saturation, 1.0 - position),
        },
        move |ui, state| {
            let tab = ColorChooserTab::Hsv;
            axis_row(
                ui,
                state,
                tab,
                0,
                "Hue",
                hue,
                0.0..=360.0,
                |state, picked| {
                    let [_, saturation, value] = state.hsv();
                    state.set_hsv(picked, saturation, value);
                },
            );
            axis_row(
                ui,
                state,
                tab,
                1,
                "Saturation",
                saturation * 100.0,
                0.0..=100.0,
                |state, picked| {
                    let [hue, _, value] = state.hsv();
                    state.set_hsv(hue, picked / 100.0, value);
                },
            );
            axis_row(
                ui,
                state,
                tab,
                2,
                "Value",
                value * 100.0,
                0.0..=100.0,
                |state, picked| {
                    let [hue, saturation, _] = state.hsv();
                    state.set_hsv(hue, saturation, picked / 100.0);
                },
            );
        },
    );
}

fn show_hsl(ui: &mut egui::Ui, state: &mut ColorChooserState) {
    let [hue, saturation, lightness] = state.hsl();
    let axis = state.axis(ColorChooserTab::Hsl);
    spectrum_layout(
        ui,
        state,
        move |painter, rect| match axis {
            0 => {
                horizontal_gradient(
                    painter,
                    rect,
                    &[Color32::from_gray(0x80), hsl_color(hue, 1.0, 0.5)],
                );
                vertical_gradient(
                    painter,
                    rect,
                    &[Color32::WHITE, Color32::TRANSPARENT, Color32::BLACK],
                );
                (saturation, 1.0 - lightness)
            }
            1 => {
                horizontal_gradient(painter, rect, &HUE_WHEEL);
                vertical_gradient(
                    painter,
                    rect,
                    &[Color32::WHITE, Color32::TRANSPARENT, Color32::BLACK],
                );
                (hue / 360.0, 1.0 - lightness)
            }
            _ => {
                horizontal_gradient(painter, rect, &HUE_WHEEL);
                vertical_gradient(painter, rect, &[Color32::TRANSPARENT, Color32::WHITE]);
                (hue / 360.0, 1.0 - saturation)
            }
        },
        move |painter, rect| match axis {
            0 => vertical_gradient(painter, rect, &HUE_STRIP),
            1 => vertical_gradient(
                painter,
                rect,
                &[
                    hsl_color(hue, 1.0, lightness),
                    hsl_color(hue, 0.0, lightness),
                ],
            ),
            _ => vertical_gradient(
                painter,
                rect,
                &[
                    Color32::WHITE,
                    hsl_color(hue, saturation, 0.5),
                    Color32::BLACK,
                ],
            ),
        },
        match axis {
            0 => hue / 360.0,
            1 => 1.0 - saturation,
            _ => 1.0 - lightness,
        },
        move |state, x, y| match axis {
            0 => state.set_hsl(hue, x, 1.0 - y),
            1 => state.set_hsl(x * 360.0, saturation, 1.0 - y),
            _ => state.set_hsl(x * 360.0, 1.0 - y, lightness),
        },
        move |state, position| match axis {
            0 => state.set_hsl(position * 360.0, saturation, lightness),
            1 => state.set_hsl(hue, 1.0 - position, lightness),
            _ => state.set_hsl(hue, saturation, 1.0 - position),
        },
        move |ui, state| {
            let tab = ColorChooserTab::Hsl;
            axis_row(
                ui,
                state,
                tab,
                0,
                "Hue",
                hue,
                0.0..=360.0,
                |state, picked| {
                    let [_, saturation, lightness] = state.hsl();
                    state.set_hsl(picked, saturation, lightness);
                },
            );
            axis_row(
                ui,
                state,
                tab,
                1,
                "Saturation",
                saturation * 100.0,
                0.0..=100.0,
                |state, picked| {
                    let [hue, _, lightness] = state.hsl();
                    state.set_hsl(hue, picked / 100.0, lightness);
                },
            );
            axis_row(
                ui,
                state,
                tab,
                2,
                "Lightness",
                lightness * 100.0,
                0.0..=100.0,
                |state, picked| {
                    let [hue, saturation, _] = state.hsl();
                    state.set_hsl(hue, saturation, picked / 100.0);
                },
            );
        },
    );
}

fn show_rgb(ui: &mut egui::Ui, state: &mut ColorChooserState) {
    let [red, green, blue] = state.rgb();
    let axis = state.axis(ColorChooserTab::Rgb);
    let corner =
        |red: f32, green: f32, blue: f32| Color32::from_rgb(red as u8, green as u8, blue as u8);
    // Each panel pins the strip's channel and spreads the other two across the
    // square, so the fill is an exact bilinear blend of its corners.
    let (corners, marker) = match axis {
        0 => (
            [
                corner(red, 0.0, 255.0),
                corner(red, 255.0, 255.0),
                corner(red, 255.0, 0.0),
                corner(red, 0.0, 0.0),
            ],
            (green / 255.0, 1.0 - blue / 255.0),
        ),
        1 => (
            [
                corner(0.0, green, 255.0),
                corner(255.0, green, 255.0),
                corner(255.0, green, 0.0),
                corner(0.0, green, 0.0),
            ],
            (red / 255.0, 1.0 - blue / 255.0),
        ),
        _ => (
            [
                corner(0.0, 255.0, blue),
                corner(255.0, 255.0, blue),
                corner(255.0, 0.0, blue),
                corner(0.0, 0.0, blue),
            ],
            (red / 255.0, 1.0 - green / 255.0),
        ),
    };
    let strip = match axis {
        0 => [corner(255.0, green, blue), corner(0.0, green, blue)],
        1 => [corner(red, 255.0, blue), corner(red, 0.0, blue)],
        _ => [corner(red, green, 255.0), corner(red, green, 0.0)],
    };
    spectrum_layout(
        ui,
        state,
        move |painter, rect| {
            bilinear(painter, rect, corners);
            marker
        },
        move |painter, rect| vertical_gradient(painter, rect, &strip),
        match axis {
            0 => 1.0 - red / 255.0,
            1 => 1.0 - green / 255.0,
            _ => 1.0 - blue / 255.0,
        },
        move |state, x, y| match axis {
            0 => state.set_rgb(red, x * 255.0, (1.0 - y) * 255.0),
            1 => state.set_rgb(x * 255.0, green, (1.0 - y) * 255.0),
            _ => state.set_rgb(x * 255.0, (1.0 - y) * 255.0, blue),
        },
        move |state, position| match axis {
            0 => state.set_rgb((1.0 - position) * 255.0, green, blue),
            1 => state.set_rgb(red, (1.0 - position) * 255.0, blue),
            _ => state.set_rgb(red, green, (1.0 - position) * 255.0),
        },
        move |ui, state| {
            let tab = ColorChooserTab::Rgb;
            axis_row(
                ui,
                state,
                tab,
                0,
                "Red",
                red,
                0.0..=255.0,
                |state, picked| {
                    let [_, green, blue] = state.rgb();
                    state.set_rgb(picked, green, blue);
                },
            );
            axis_row(
                ui,
                state,
                tab,
                1,
                "Green",
                green,
                0.0..=255.0,
                |state, picked| {
                    let [red, _, blue] = state.rgb();
                    state.set_rgb(red, picked, blue);
                },
            );
            axis_row(
                ui,
                state,
                tab,
                2,
                "Blue",
                blue,
                0.0..=255.0,
                |state, picked| {
                    let [red, green, _] = state.rgb();
                    state.set_rgb(red, green, picked);
                },
            );
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut code = state.code.clone();
                if theme::text_field(ui, 74.0, &mut code).changed() {
                    if let Some(color) = parse_hex(&code) {
                        let [red, green, blue] = channels(color);
                        state.set_rgb(red, green, blue);
                    }
                    state.code = code;
                }
                theme::label(ui, "Color Code");
            });
        },
    );
}

fn show_cmyk(ui: &mut egui::Ui, state: &mut ColorChooserState) {
    let [cyan, magenta, yellow, black] = state.cmyk();
    let axis = state.axis(ColorChooserTab::Cmyk);
    let corner = |cyan: f32, magenta: f32, yellow: f32| {
        let [red, green, blue] = cmyk_to_rgb(cyan, magenta, yellow, black);
        Color32::from_rgb(red as u8, green as u8, blue as u8)
    };
    // `cmyk_to_rgb` is separable per channel, so this square is bilinear too.
    let (corners, marker) = match axis {
        0 => (
            [
                corner(cyan, 0.0, 1.0),
                corner(cyan, 1.0, 1.0),
                corner(cyan, 1.0, 0.0),
                corner(cyan, 0.0, 0.0),
            ],
            (magenta, 1.0 - yellow),
        ),
        1 => (
            [
                corner(0.0, magenta, 1.0),
                corner(1.0, magenta, 1.0),
                corner(1.0, magenta, 0.0),
                corner(0.0, magenta, 0.0),
            ],
            (cyan, 1.0 - yellow),
        ),
        _ => (
            [
                corner(0.0, 1.0, yellow),
                corner(1.0, 1.0, yellow),
                corner(1.0, 0.0, yellow),
                corner(0.0, 0.0, yellow),
            ],
            (cyan, 1.0 - magenta),
        ),
    };
    let strip = match axis {
        0 => [corner(1.0, magenta, yellow), corner(0.0, magenta, yellow)],
        1 => [corner(cyan, 1.0, yellow), corner(cyan, 0.0, yellow)],
        _ => [corner(cyan, magenta, 1.0), corner(cyan, magenta, 0.0)],
    };
    spectrum_layout(
        ui,
        state,
        move |painter, rect| {
            bilinear(painter, rect, corners);
            marker
        },
        move |painter, rect| vertical_gradient(painter, rect, &strip),
        match axis {
            0 => 1.0 - cyan,
            1 => 1.0 - magenta,
            _ => 1.0 - yellow,
        },
        move |state, x, y| match axis {
            0 => state.set_cmyk(cyan, x, 1.0 - y, black),
            1 => state.set_cmyk(x, magenta, 1.0 - y, black),
            _ => state.set_cmyk(x, 1.0 - y, yellow, black),
        },
        move |state, position| match axis {
            0 => state.set_cmyk(1.0 - position, magenta, yellow, black),
            1 => state.set_cmyk(cyan, 1.0 - position, yellow, black),
            _ => state.set_cmyk(cyan, magenta, 1.0 - position, black),
        },
        move |ui, state| {
            let tab = ColorChooserTab::Cmyk;
            axis_row(
                ui,
                state,
                tab,
                0,
                "Cyan",
                cyan * 255.0,
                0.0..=255.0,
                |state, picked| {
                    let [_, magenta, yellow, black] = state.cmyk();
                    state.set_cmyk(picked / 255.0, magenta, yellow, black);
                },
            );
            axis_row(
                ui,
                state,
                tab,
                1,
                "Magenta",
                magenta * 255.0,
                0.0..=255.0,
                |state, picked| {
                    let [cyan, _, yellow, black] = state.cmyk();
                    state.set_cmyk(cyan, picked / 255.0, yellow, black);
                },
            );
            axis_row(
                ui,
                state,
                tab,
                2,
                "Yellow",
                yellow * 255.0,
                0.0..=255.0,
                |state, picked| {
                    let [cyan, magenta, _, black] = state.cmyk();
                    state.set_cmyk(cyan, magenta, picked / 255.0, black);
                },
            );
            // Java gives black no spectrum axis, so it gets a plain label.
            ui.horizontal(|ui| {
                ui.add_space(theme::RADIO_WIDTH);
                theme::label_sized(ui, AXIS_LABEL_WIDTH - theme::RADIO_WIDTH, "Black");
                slider_and_spinner(ui, state, black * 255.0, 0.0..=255.0, |state, picked| {
                    let [cyan, magenta, yellow, _] = state.cmyk();
                    state.set_cmyk(cyan, magenta, yellow, picked / 255.0);
                });
            });
        },
    );
}

/// The square + strip + controls arrangement shared by the four numeric tabs.
#[allow(clippy::too_many_arguments)]
fn spectrum_layout(
    ui: &mut egui::Ui,
    state: &mut ColorChooserState,
    paint_square: impl FnOnce(&egui::Painter, Rect) -> (f32, f32),
    paint_strip: impl FnOnce(&egui::Painter, Rect),
    strip_position: f32,
    pick_square: impl FnOnce(&mut ColorChooserState, f32, f32),
    pick_strip: impl FnOnce(&mut ColorChooserState, f32),
    controls: impl FnOnce(&mut egui::Ui, &mut ColorChooserState),
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        let (square, _) = ui.allocate_exact_size(SPECTRUM_SIZE + Vec2::splat(2.0), Sense::hover());
        let (strip, _) = ui.allocate_exact_size(
            Vec2::new(STRIP_WIDTH + 2.0, SPECTRUM_SIZE.y + 2.0),
            Sense::hover(),
        );
        let square = square.shrink(1.0);
        let strip = strip.shrink(1.0);

        let marker = paint_square(ui.painter(), square);
        crosshair(
            ui.painter(),
            Pos2::new(
                square.left() + marker.0.clamp(0.0, 1.0) * square.width(),
                square.top() + marker.1.clamp(0.0, 1.0) * square.height(),
            ),
        );
        outline(ui.painter(), square);
        if let Some(picked) = drag_pick(ui, square, 3) {
            pick_square(state, picked.x, picked.y);
        }

        paint_strip(ui.painter(), strip);
        strip_marker(ui.painter(), strip, strip_position.clamp(0.0, 1.0));
        outline(ui.painter(), strip);
        if let Some(picked) = drag_pick(ui, strip, 4) {
            pick_strip(state, picked.y);
        }

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 9.0;
            controls(ui, state);
        });
    });
}

/// One "radio + slider + spinner" row of a spectrum panel.
#[allow(clippy::too_many_arguments)]
fn axis_row(
    ui: &mut egui::Ui,
    state: &mut ColorChooserState,
    tab: ColorChooserTab,
    index: usize,
    label: &str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    apply: impl Fn(&mut ColorChooserState, f32),
) {
    ui.horizontal(|ui| {
        if theme::radio(ui, state.axis(tab) == index, label).clicked() {
            state.set_axis(tab, index);
        }
        let used = ui.min_rect().width();
        if used < AXIS_LABEL_WIDTH {
            ui.add_space(AXIS_LABEL_WIDTH - used);
        }
        slider_and_spinner(ui, state, value, range, apply);
    });
}

fn slider_and_spinner(
    ui: &mut egui::Ui,
    state: &mut ColorChooserState,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    apply: impl Fn(&mut ColorChooserState, f32),
) {
    let width = 190.0;
    let mut slider = value.round();
    if java_color_slider(ui, width, &mut slider, range.clone()).changed() {
        apply(state, slider);
    }
    let mut spun = value.round();
    if theme::spinner_decimals(ui, SPINNER_WIDTH, &mut spun, range, 1.0, Some(0)).changed() {
        apply(state, spun);
    }
}

fn java_color_slider(
    ui: &mut egui::Ui,
    width: f32,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
) -> egui::Response {
    let (rect, mut response) =
        ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click_and_drag());
    let left = rect.left() + 6.5;
    let right = rect.right() - 6.5;
    let start = *range.start();
    let end = *range.end();
    if (response.clicked() || response.dragged())
        && let Some(pointer) = response.interact_pointer_pos()
    {
        *value = (start + (pointer.x - left) / (right - left) * (end - start))
            .round()
            .clamp(start, end);
        response.request_focus();
        response.mark_changed();
    }
    if response.has_focus() {
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
        let delta = ui.input(|input| {
            i32::from(input.key_pressed(egui::Key::ArrowRight))
                - i32::from(input.key_pressed(egui::Key::ArrowLeft))
        });
        if delta != 0 {
            *value = (*value + delta as f32).clamp(start, end);
            response.mark_changed();
        }
    }
    let center = Pos2::new(
        egui::lerp(left..=right, (*value - start) / (end - start)),
        rect.center().y,
    );
    let palette = theme::palette();
    ui.painter().line_segment(
        [Pos2::new(left, center.y), Pos2::new(right, center.y)],
        Stroke::new(6.0, palette.control_background),
    );
    ui.painter().line_segment(
        [Pos2::new(left, center.y), center],
        Stroke::new(6.0, palette.accent),
    );
    ui.painter()
        .circle_filled(center, 6.5, palette.button_background);
    ui.painter()
        .circle_stroke(center, 6.5, Stroke::new(1.2, palette.accent_hovered));
    response
}

/// Swing's preview: the colour the dialog opened with beside the new one.
fn split_preview(ui: &mut egui::Ui, previous: u32, current: u32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(60.0, 30.0), Sense::hover());
    ui.painter().rect_filled(
        Rect::from_min_max(rect.min, Pos2::new(rect.center().x, rect.bottom())),
        CornerRadius::ZERO,
        color32(previous),
    );
    ui.painter().rect_filled(
        Rect::from_min_max(Pos2::new(rect.center().x, rect.top()), rect.max),
        CornerRadius::ZERO,
        color32(current),
    );
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        Stroke::new(1.0, Color32::from_gray(0x88)),
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, Color32::from_gray(0x70)),
        StrokeKind::Inside,
    );
}

fn eyedropper(ui: &mut egui::Ui) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, theme::palette().field_background);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, theme::palette().control_border),
        StrokeKind::Inside,
    );
    let stroke = Stroke::new(1.4, theme::palette().text);
    let inner = rect.shrink(6.0);
    ui.painter().line_segment(
        [
            Pos2::new(inner.right(), inner.top()),
            Pos2::new(inner.left() + inner.width() * 0.3, inner.bottom() - 2.0),
        ],
        stroke,
    );
    ui.painter().line_segment(
        [
            Pos2::new(inner.left(), inner.bottom()),
            Pos2::new(inner.left() + inner.width() * 0.3, inner.bottom() - 2.0),
        ],
        stroke,
    );
    response.on_hover_text("Pick color").clicked()
}

#[cfg(windows)]
fn sample_screen_color(ui: &mut egui::Ui, state: &mut ColorChooserState) {
    use windows_sys::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{GetDC, GetPixel, ReleaseDC},
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON},
            WindowsAndMessaging::GetCursorPos,
        },
    };
    // A user-initiated eyedropper samples only the pixel under the cursor.
    unsafe {
        if GetAsyncKeyState(VK_ESCAPE as i32) < 0 {
            state.picking_screen = false;
            return;
        }
        let pressed = GetAsyncKeyState(VK_LBUTTON as i32) < 0;
        if !pressed {
            state.pick_released = true;
        }
        let mut point = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut point) != 0 {
            let dc = GetDC(std::ptr::null_mut());
            if !dc.is_null() {
                let color = GetPixel(dc, point.x, point.y);
                ReleaseDC(std::ptr::null_mut(), dc);
                if color != u32::MAX {
                    state.set_rgb(
                        (color & 255) as f32,
                        ((color >> 8) & 255) as f32,
                        ((color >> 16) & 255) as f32,
                    );
                }
            }
        }
        if pressed && state.pick_released {
            state.picking_screen = false;
        }
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(16));
}

#[cfg(not(windows))]
fn sample_screen_color(_ui: &mut egui::Ui, state: &mut ColorChooserState) {
    state.picking_screen = false;
}

/// Palette values come from the same bundled source as the Java dialog.
fn palette_colors(name: &str) -> Vec<(String, u32)> {
    const SOURCE: &str = include_str!(
        "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/ColorButton.java"
    );
    let declaration = format!("{name} [] = {{");
    let Some(body) = SOURCE
        .split_once(&declaration)
        .map(|(_, tail)| tail.split("};").next().unwrap_or(tail))
    else {
        return Vec::new();
    };
    body.lines()
        .filter_map(|line| {
            let (_, rest) = line.split_once("new ColorCode(\"")?;
            let (label, rest) = rest.split_once('"')?;
            let (_, hex) = rest.split_once("0x")?;
            let hex = hex.split(')').next()?;
            Some((label.to_owned(), u32::from_str_radix(hex.trim(), 16).ok()?))
        })
        .collect()
}

fn palette_combo(ui: &mut egui::Ui, state: &mut ColorChooserState, name: &str) {
    let colors = palette_colors(name);
    let selected = colors
        .iter()
        .find(|(_, color)| *color == state.color & 0x00ff_ffff)
        .map(|(name, _)| name.as_str())
        .unwrap_or("");
    egui::ComboBox::from_id_salt(name)
        .width(ui.available_width())
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (label, color) in colors {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(24.0, 14.0), Sense::hover());
                    ui.painter().rect_filled(
                        rect,
                        0.0,
                        Color32::from_rgb((color >> 16) as u8, (color >> 8) as u8, color as u8),
                    );
                    if ui
                        .selectable_label(color == state.color & 0x00ff_ffff, label)
                        .clicked()
                    {
                        let [r, g, b] = channels(color);
                        state.set_rgb(r, g, b);
                        ui.close();
                    }
                });
            }
        });
}
/// Reports the normalized pointer position while a canvas is pressed.
fn drag_pick(ui: &mut egui::Ui, rect: Rect, salt: u64) -> Option<Vec2> {
    let response = ui.interact(
        rect,
        ui.id().with("chooser_canvas").with(salt),
        Sense::click_and_drag(),
    );
    if !(response.clicked() || response.dragged()) {
        return None;
    }
    let pointer = response.interact_pointer_pos()?;
    Some(Vec2::new(
        ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0),
        ((pointer.y - rect.top()) / rect.height()).clamp(0.0, 1.0),
    ))
}

fn outline(painter: &egui::Painter, rect: Rect) {
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, Color32::BLACK),
        StrokeKind::Outside,
    );
}

fn crosshair(painter: &egui::Painter, center: Pos2) {
    painter.circle_stroke(center, 5.0, Stroke::new(2.0, Color32::WHITE));
    painter.circle_stroke(center, 5.0, Stroke::new(1.0, Color32::BLACK));
}

fn strip_marker(painter: &egui::Painter, rect: Rect, position: f32) {
    let y = rect.top() + position * rect.height();
    for (x, direction) in [(rect.left(), 1.0), (rect.right(), -1.0)] {
        painter.add(egui::Shape::convex_polygon(
            vec![
                Pos2::new(x, y - 4.0),
                Pos2::new(x + direction * 6.0, y),
                Pos2::new(x, y + 4.0),
            ],
            Color32::BLACK,
            Stroke::new(1.0, Color32::WHITE),
        ));
    }
}

/// Fills `rect` with a quad whose four corners carry their own colour, which
/// covers every gradient in the chooser that is linear along both axes.
fn bilinear(painter: &egui::Painter, rect: Rect, corners: [Color32; 4]) {
    let mut mesh = egui::Mesh::default();
    let points = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    for (point, color) in points.into_iter().zip(corners) {
        mesh.colored_vertex(point, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

fn horizontal_gradient(painter: &egui::Painter, rect: Rect, stops: &[Color32]) {
    gradient(painter, rect, stops, true);
}

fn vertical_gradient(painter: &egui::Painter, rect: Rect, stops: &[Color32]) {
    gradient(painter, rect, stops, false);
}

fn gradient(painter: &egui::Painter, rect: Rect, stops: &[Color32], horizontal: bool) {
    if stops.len() < 2 {
        return;
    }
    let steps = stops.len() - 1;
    for step in 0..steps {
        let start = step as f32 / steps as f32;
        let end = (step + 1) as f32 / steps as f32;
        let band = if horizontal {
            Rect::from_min_max(
                Pos2::new(rect.left() + start * rect.width(), rect.top()),
                Pos2::new(rect.left() + end * rect.width(), rect.bottom()),
            )
        } else {
            Rect::from_min_max(
                Pos2::new(rect.left(), rect.top() + start * rect.height()),
                Pos2::new(rect.right(), rect.top() + end * rect.height()),
            )
        };
        let (from, to) = (stops[step], stops[step + 1]);
        let corners = if horizontal {
            [from, to, to, from]
        } else {
            [from, from, to, to]
        };
        bilinear(painter, band, corners);
    }
}

const HUE_WHEEL: [Color32; 7] = [
    Color32::from_rgb(255, 0, 0),
    Color32::from_rgb(255, 255, 0),
    Color32::from_rgb(0, 255, 0),
    Color32::from_rgb(0, 255, 255),
    Color32::from_rgb(0, 0, 255),
    Color32::from_rgb(255, 0, 255),
    Color32::from_rgb(255, 0, 0),
];

/// The hue strip runs the wheel the other way round, as Swing's does.
const HUE_STRIP: [Color32; 7] = [
    Color32::from_rgb(255, 0, 0),
    Color32::from_rgb(255, 0, 255),
    Color32::from_rgb(0, 0, 255),
    Color32::from_rgb(0, 255, 255),
    Color32::from_rgb(0, 255, 0),
    Color32::from_rgb(255, 255, 0),
    Color32::from_rgb(255, 0, 0),
];

fn channels(color: u32) -> [f32; 3] {
    [
        ((color >> 16) & 0xff) as f32,
        ((color >> 8) & 0xff) as f32,
        (color & 0xff) as f32,
    ]
}

fn pack(red: f32, green: f32, blue: f32) -> u32 {
    let clamp = |value: f32| value.round().clamp(0.0, 255.0) as u32;
    0xff00_0000 | (clamp(red) << 16) | (clamp(green) << 8) | clamp(blue)
}

fn color32(color: u32) -> Color32 {
    let [red, green, blue] = channels(color);
    Color32::from_rgb(red as u8, green as u8, blue as u8)
}

fn hsv_color(hue: f32, saturation: f32, value: f32) -> Color32 {
    let [red, green, blue] = hsv_to_rgb(hue, saturation, value);
    Color32::from_rgb(red as u8, green as u8, blue as u8)
}

fn hsl_color(hue: f32, saturation: f32, lightness: f32) -> Color32 {
    let [red, green, blue] = hsl_to_rgb(hue, saturation, lightness);
    Color32::from_rgb(red as u8, green as u8, blue as u8)
}

fn rgb_to_hsv(red: f32, green: f32, blue: f32) -> [f32; 3] {
    let (red, green, blue) = (red / 255.0, green / 255.0, blue / 255.0);
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    let delta = max - min;
    let saturation = if max <= f32::EPSILON {
        0.0
    } else {
        delta / max
    };
    [hue_of(red, green, blue, max, delta), saturation, max]
}

fn hsv_to_rgb(hue: f32, saturation: f32, value: f32) -> [f32; 3] {
    let value = value.clamp(0.0, 1.0);
    let chroma = value * saturation.clamp(0.0, 1.0);
    let [red, green, blue] = hue_ramp(hue, chroma);
    let offset = value - chroma;
    [
        (red + offset) * 255.0,
        (green + offset) * 255.0,
        (blue + offset) * 255.0,
    ]
}

fn rgb_to_hsl(red: f32, green: f32, blue: f32) -> [f32; 3] {
    let (red, green, blue) = (red / 255.0, green / 255.0, blue / 255.0);
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    let delta = max - min;
    let lightness = (max + min) * 0.5;
    let saturation = if delta <= f32::EPSILON {
        0.0
    } else {
        delta / (1.0 - (2.0 * lightness - 1.0).abs())
    };
    [
        hue_of(red, green, blue, max, delta),
        saturation.clamp(0.0, 1.0),
        lightness,
    ]
}

fn hsl_to_rgb(hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let lightness = lightness.clamp(0.0, 1.0);
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation.clamp(0.0, 1.0);
    let [red, green, blue] = hue_ramp(hue, chroma);
    let offset = lightness - chroma * 0.5;
    [
        (red + offset) * 255.0,
        (green + offset) * 255.0,
        (blue + offset) * 255.0,
    ]
}

fn rgb_to_cmyk(red: f32, green: f32, blue: f32) -> [f32; 4] {
    let (red, green, blue) = (red / 255.0, green / 255.0, blue / 255.0);
    let black = 1.0 - red.max(green).max(blue);
    if black >= 1.0 - f32::EPSILON {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let remaining = 1.0 - black;
    [
        (1.0 - red - black) / remaining,
        (1.0 - green - black) / remaining,
        (1.0 - blue - black) / remaining,
        black,
    ]
}

fn cmyk_to_rgb(cyan: f32, magenta: f32, yellow: f32, black: f32) -> [f32; 3] {
    let remaining = 1.0 - black.clamp(0.0, 1.0);
    [
        255.0 * (1.0 - cyan.clamp(0.0, 1.0)) * remaining,
        255.0 * (1.0 - magenta.clamp(0.0, 1.0)) * remaining,
        255.0 * (1.0 - yellow.clamp(0.0, 1.0)) * remaining,
    ]
}

fn hue_of(red: f32, green: f32, blue: f32, max: f32, delta: f32) -> f32 {
    if delta <= f32::EPSILON {
        return 0.0;
    }
    let hue = if (max - red).abs() <= f32::EPSILON {
        ((green - blue) / delta).rem_euclid(6.0)
    } else if (max - green).abs() <= f32::EPSILON {
        (blue - red) / delta + 2.0
    } else {
        (red - green) / delta + 4.0
    };
    (hue * 60.0).rem_euclid(360.0)
}

fn hue_ramp(hue: f32, chroma: f32) -> [f32; 3] {
    let sector = hue.rem_euclid(360.0) / 60.0;
    let slope = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    match sector as u32 {
        0 => [chroma, slope, 0.0],
        1 => [slope, chroma, 0.0],
        2 => [0.0, chroma, slope],
        3 => [0.0, slope, chroma],
        4 => [slope, 0.0, chroma],
        _ => [chroma, 0.0, slope],
    }
}

/// Parses `#RRGGBB` or `RRGGBB` into Java's opaque colour.
pub fn parse_hex(text: &str) -> Option<u32> {
    let text = text.trim().trim_start_matches('#');
    if text.len() != 6 {
        return None;
    }
    u32::from_str_radix(text, 16)
        .ok()
        .map(|value| 0xff00_0000 | value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_color_double_click_accepts_and_remembers_the_selection() {
        let ctx = egui::Context::default();
        let recent_key = egui::Id::new("furniture_recent_colors");
        let chosen = 0xff_123457;
        ctx.data_mut(|data| data.insert_temp(recent_key, vec![0xff_abcdef, chosen]));
        let mut state = ColorChooserState::new(0xff_ffffff);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(800.0, 600.0),
            )),
            ..Default::default()
        };
        let output = ctx.run_ui(input.clone(), |ui| {
            ui.set_width(570.0);
            show(ui, &mut state, "OK", "Cancel");
        });
        fn find_swatch(shape: &egui::Shape) -> Option<Rect> {
            match shape {
                egui::Shape::Rect(rect) if rect.fill == Color32::from_rgb(0x12, 0x34, 0x57) => {
                    Some(rect.rect)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(find_swatch),
                _ => None,
            }
        }
        let swatch = output
            .shapes
            .iter()
            .find_map(|shape| find_swatch(&shape.shape))
            .unwrap();
        assert_eq!(swatch.size(), Vec2::splat(20.0));
        for index in 0..2 {
            let mut click = input.clone();
            click.time = Some(1.0 + index as f64 * 0.1);
            click
                .events
                .push(egui::Event::PointerMoved(swatch.center()));
            for pressed in [true, false] {
                click.events.push(egui::Event::PointerButton {
                    pos: swatch.center(),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            let mut action = ColorChooserAction::None;
            let _ = ctx.run_ui(click, |ui| {
                ui.set_width(570.0);
                action = show(ui, &mut state, "OK", "Cancel");
            });
            assert_eq!(state.color, chosen);
            assert_eq!(
                action,
                if index == 0 {
                    ColorChooserAction::None
                } else {
                    ColorChooserAction::Ok
                }
            );
        }
        assert_eq!(
            ctx.data(|data| data.get_temp::<Vec<u32>>(recent_key))
                .unwrap()[0],
            chosen
        );
    }

    fn close(left: [f32; 3], right: [f32; 3]) -> bool {
        left.iter()
            .zip(right)
            .all(|(left, right)| (left - right).abs() < 0.6)
    }

    #[test]
    fn editing_a_color_model_preserves_its_entered_channels() {
        let mut state = ColorChooserState::new(0xff_000000);
        state.set_cmyk(0.0, 0.0, 1.0 / 255.0, 1.0);
        assert_eq!(state.color, 0xff_000000);
        assert_eq!(state.cmyk(), [0.0, 0.0, 1.0 / 255.0, 1.0]);
        state.set_hsv(200.0, 0.55, 0.52);
        assert_eq!(state.hsv(), [200.0, 0.55, 0.52]);
        state.set_hsl(201.0, 0.38, 0.39);
        assert_eq!(state.hsl(), [201.0, 0.38, 0.39]);
        state.set_rgb(255.0, 255.0, 255.0);
        assert_eq!(state.cmyk(), [0.0; 4]);
    }

    #[test]
    fn hsv_round_trips_through_rgb() {
        for color in [[12.0, 200.0, 90.0], [255.0, 0.0, 0.0], [30.0, 30.0, 30.0]] {
            let [hue, saturation, value] = rgb_to_hsv(color[0], color[1], color[2]);
            assert!(
                close(hsv_to_rgb(hue, saturation, value), color),
                "{color:?}"
            );
        }
    }

    #[test]
    fn hsl_round_trips_through_rgb() {
        for color in [
            [12.0, 200.0, 90.0],
            [0.0, 0.0, 255.0],
            [240.0, 240.0, 240.0],
        ] {
            let [hue, saturation, lightness] = rgb_to_hsl(color[0], color[1], color[2]);
            assert!(
                close(hsl_to_rgb(hue, saturation, lightness), color),
                "{color:?}"
            );
        }
    }

    #[test]
    fn cmyk_round_trips_through_rgb() {
        for color in [[12.0, 200.0, 90.0], [255.0, 255.0, 255.0], [0.0, 0.0, 0.0]] {
            let [cyan, magenta, yellow, black] = rgb_to_cmyk(color[0], color[1], color[2]);
            assert!(
                close(cmyk_to_rgb(cyan, magenta, yellow, black), color),
                "{color:?}"
            );
        }
    }

    #[test]
    fn resetting_restores_the_color_the_chooser_opened_with() {
        let mut state = ColorChooserState::new(0xff_336699);
        state.set_rgb(1.0, 2.0, 3.0);
        assert_eq!(state.color, 0xff_010203);
        state.reset();
        assert_eq!(state.color, 0xff_336699);
        assert_eq!(state.hex, "#336699");
    }

    #[test]
    fn hex_accepts_both_spellings_and_rejects_junk() {
        assert_eq!(parse_hex("#12aBcD"), Some(0xff_12abcd));
        assert_eq!(parse_hex("12ABCD"), Some(0xff_12abcd));
        assert_eq!(parse_hex("bad"), None);
    }

    #[test]
    fn grey_keeps_the_hue_the_user_last_chose() {
        let mut state = ColorChooserState::new(0xff_ff0000);
        state.set_hsv(210.0, 0.0, 0.5);
        assert!((state.hsv()[0] - 210.0).abs() < 0.001);
    }

    #[test]
    fn every_tab_keeps_its_own_spectrum_axis() {
        let mut state = ColorChooserState::new(0xff_ffffff);
        state.set_axis(ColorChooserTab::Hsv, 2);
        state.set_axis(ColorChooserTab::Rgb, 1);
        assert_eq!(state.axis(ColorChooserTab::Hsv), 2);
        assert_eq!(state.axis(ColorChooserTab::Hsl), 0);
        assert_eq!(state.axis(ColorChooserTab::Rgb), 1);
        assert_eq!(state.axis(ColorChooserTab::Cmyk), 0);
    }
}
