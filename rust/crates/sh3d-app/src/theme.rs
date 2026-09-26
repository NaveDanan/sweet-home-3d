//! The application-wide colour themes of the main window.
//!
//! Every chrome colour of the shell — ribbon, sidebar card, plan card, 3D card,
//! tables, rulers and the plan canvas itself — is read from the [`Palette`] of
//! the [`AppTheme`] that is currently active, so a theme switch repaints the
//! whole window without any widget keeping a private copy of a colour.
//!
//! The three palettes reproduce the reference HTML mock-up
//! (`New-UI_Mock.html`): its `body.theme-light` block, its `:root` dark block
//! and its `body.theme-cowboy` blueprint block. Field names follow the CSS
//! custom properties of that mock so the two can be diffed by eye.
//!
//! Only this Rust application is themed. The bundled Java sources stay the
//! Swing reference they have always been.

use eframe::egui::{
    Color32, CornerRadius, Id, LayerId, Order, Painter, Rect, Shadow, Shape, Stroke, StrokeKind,
    Ui, pos2, vec2,
};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard};

/// One of the three colour themes the main window can wear.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AppTheme {
    /// The updated bright theme: soft blue-grey window, white cards.
    #[default]
    Light,
    /// The neutral dark theme.
    Dark,
    /// Warm umber chrome around a deep blueprint-blue drafting canvas.
    Cowboy,
}

impl AppTheme {
    /// Every theme in the order the toggle cycles through them.
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::Cowboy];

    /// The next theme of the cycle, which is what the header toggle applies.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Cowboy,
            Self::Cowboy => Self::Light,
        }
    }

    /// Human readable name shown on the header toggle.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::Cowboy => "Cowboy",
        }
    }

    /// Stable identifier used to persist the choice in the preferences.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Cowboy => "cowboy",
        }
    }

    /// Parses a persisted [`AppTheme::key`], ignoring case and surrounding
    /// whitespace. Unknown values fall back to [`AppTheme::Light`].
    #[must_use]
    pub fn from_key(key: &str) -> Self {
        match key.trim().to_ascii_lowercase().as_str() {
            "dark" => Self::Dark,
            "cowboy" => Self::Cowboy,
            _ => Self::Light,
        }
    }

    /// Whether the theme paints light content on dark surfaces. Widgets that
    /// have to derive a colour (a bevel, a ghost, a disabled tint) brighten
    /// instead of darkening when this is true.
    #[must_use]
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::Cowboy)
    }

    /// Whether the plan canvas is a saturated drafting surface rather than a
    /// neutral one. Overlays that assume a grey canvas (ghosts, washes, raster
    /// previews) fall back to the ink colour instead of a grey when this holds.
    #[must_use]
    pub const fn is_blueprint(self) -> bool {
        matches!(self, Self::Cowboy)
    }

    /// The palette of this theme.
    #[must_use]
    pub const fn palette(self) -> Palette {
        match self {
            Self::Light => LIGHT,
            Self::Dark => DARK,
            Self::Cowboy => COWBOY,
        }
    }

    const fn tag(self) -> u8 {
        match self {
            Self::Light => 0,
            Self::Dark => 1,
            Self::Cowboy => 2,
        }
    }

    const fn from_tag(tag: u8) -> Self {
        match tag {
            1 => Self::Dark,
            2 => Self::Cowboy,
            _ => Self::Light,
        }
    }
}

/// Every colour and metric one theme contributes to the main window.
///
/// The field order mirrors the CSS custom properties of the reference mock-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// Colour of the window behind the three cards (`--bg-window`).
    ///
    /// The header shares it: the reference design lets the header lie in the
    /// background so the only edges on screen are the cards'.
    pub window: Color32,
    /// Sidebar card surface (`--bg-sidebar`).
    pub sidebar: Color32,
    /// Plan and 3D canvas surface (`--bg-editor`).
    pub editor: Color32,
    /// Floating panel surface (`--bg-panel`).
    pub panel: Color32,
    /// Idle button fill (`--bg-btn`).
    pub button: Color32,
    /// Hovered button fill (`--bg-btn-hover`).
    pub button_hovered: Color32,
    /// Pressed or selected button fill (`--bg-btn-active`).
    pub button_active: Color32,
    /// Text input fill (`--bg-input`).
    pub input: Color32,
    /// Table header fill (`--bg-table-header`).
    pub table_header: Color32,
    /// Hovered table row fill (`--bg-table-hover`).
    pub table_hover: Color32,
    /// Card footer fill (`--bg-footer`).
    pub footer: Color32,
    /// Card and separator borders (`--border-color`).
    pub border: Color32,
    /// Button borders (`--border-btn`).
    pub button_border: Color32,
    /// Accent used by hovered splitters and focus rings (`--resizer-hover`).
    pub accent: Color32,
    /// Body text (`--text-main`).
    pub text: Color32,
    /// Secondary text (`--text-muted`).
    pub text_muted: Color32,
    /// Group labels and captions (`--text-label`).
    pub text_label: Color32,
    /// Emphasised titles (`--text-title`).
    pub text_title: Color32,
    /// Stroke of line icons (`--icon-stroke`).
    pub icon: Color32,
    /// Hover wash of menu items and rows (`--hover-bg`).
    pub hover: Color32,
    /// Indicator of the active toggle (`--active-indicator`).
    pub active_indicator: Color32,
    /// Checked checkbox fill (`--checkbox-bg`).
    pub checkbox: Color32,
    /// Checked checkbox border (`--checkbox-border`).
    pub checkbox_border: Color32,
    /// Ruler strip fill (`--ruler-bg`).
    pub ruler: Color32,
    /// Ruler graduations text (`--ruler-text`).
    pub ruler_text: Color32,
    /// Ruler tick lines (`--ruler-line`).
    pub ruler_line: Color32,
    /// Major plan grid line, already composited over [`Palette::editor`].
    pub grid_major: Color32,
    /// Minor plan grid line, already composited over [`Palette::editor`].
    pub grid_minor: Color32,
    /// Compass ink (`--compass-color`).
    pub compass: Color32,
    /// Default plan ink: wall outlines, dimensions and text that carry no
    /// explicit colour of their own.
    pub plan_ink: Color32,
    /// Selected row and selected plan item fill.
    pub selection: Color32,
    /// Text drawn on [`Palette::selection`].
    pub on_selection: Color32,
    /// Text of a disabled control.
    pub disabled_text: Color32,
    /// Card drop shadow.
    pub shadow: Color32,
}

impl Palette {
    /// Corner radius shared by the three main cards (`--panel-radius`).
    pub const CARD_RADIUS: u8 = 8;
    /// Corner radius of ribbon buttons and menu items.
    pub const BUTTON_RADIUS: u8 = 6;
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb(
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    )
}

/// `body.theme-light` of the reference mock-up.
const LIGHT: Palette = Palette {
    window: rgb(0xeef1f5),
    sidebar: rgb(0xffffff),
    editor: rgb(0xffffff),
    panel: rgb(0xffffff),
    button: rgb(0xffffff),
    button_hovered: rgb(0xf0f3f6),
    button_active: rgb(0xe2e7ec),
    input: rgb(0xf4f4f4),
    table_header: rgb(0xfafafa),
    table_hover: rgb(0xf0f4f9),
    footer: rgb(0xffffff),
    border: rgb(0xd8dde3),
    button_border: rgb(0xcfd6dc),
    accent: rgb(0x1877f2),
    text: rgb(0x333333),
    text_muted: rgb(0x6e6e6e),
    text_label: rgb(0x8c959f),
    text_title: rgb(0x24292f),
    icon: rgb(0x555555),
    hover: rgb(0xeaeaea),
    active_indicator: rgb(0x000000),
    checkbox: rgb(0x0078d4),
    checkbox_border: rgb(0x005a9e),
    ruler: rgb(0xfbfbfb),
    ruler_text: rgb(0x333333),
    ruler_line: rgb(0xbbbbbb),
    // `rgba(0, 0, 0, 0.26)` and `rgba(0, 0, 0, 0.07)` over `--bg-editor`.
    grid_major: rgb(0xbdbdbd),
    grid_minor: rgb(0xededed),
    compass: rgb(0x222222),
    plan_ink: rgb(0x1a1a1a),
    selection: rgb(0x0078d4),
    on_selection: rgb(0xffffff),
    disabled_text: rgb(0x9aa0a6),
    shadow: Color32::from_black_alpha(38),
};

/// The `:root` block of the reference mock-up.
const DARK: Palette = Palette {
    window: rgb(0x111111),
    sidebar: rgb(0x181818),
    editor: rgb(0x181818),
    panel: rgb(0x181818),
    button: rgb(0x262626),
    button_hovered: rgb(0x333333),
    button_active: rgb(0x3c3c3c),
    input: rgb(0x222222),
    table_header: rgb(0x202020),
    table_hover: rgb(0x262626),
    footer: rgb(0x181818),
    border: rgb(0x303030),
    button_border: rgb(0x383838),
    accent: rgb(0x0078d4),
    text: rgb(0xcccccc),
    text_muted: rgb(0x858585),
    text_label: rgb(0x777777),
    text_title: rgb(0xe0e0e0),
    icon: rgb(0xaaaaaa),
    hover: rgb(0x262626),
    active_indicator: rgb(0xffffff),
    checkbox: rgb(0x0078d4),
    checkbox_border: rgb(0x005a9e),
    ruler: rgb(0x1e1e1e),
    ruler_text: rgb(0xaaaaaa),
    ruler_line: rgb(0x333333),
    // `rgba(255, 255, 255, 0.16)` and `rgba(255, 255, 255, 0.04)` over
    // `--bg-editor`.
    grid_major: rgb(0x3d3d3d),
    grid_minor: rgb(0x1f1f1f),
    compass: rgb(0xcccccc),
    plan_ink: rgb(0xdcdcdc),
    selection: rgb(0x0078d4),
    on_selection: rgb(0xffffff),
    disabled_text: rgb(0x6d6d6d),
    shadow: Color32::from_black_alpha(90),
};

/// `body.theme-cowboy` of the reference mock-up: warm umber chrome and
/// burnished copper accents around a deep blueprint-blue canvas.
const COWBOY: Palette = Palette {
    window: rgb(0x14110f),
    sidebar: rgb(0x27211d),
    editor: rgb(0x1b4f8d),
    panel: rgb(0x27211d),
    button: rgb(0x1e1916),
    button_hovered: rgb(0x352c27),
    button_active: rgb(0x4a3e37),
    input: rgb(0x1e1916),
    table_header: rgb(0x1e1916),
    table_hover: rgb(0x352c27),
    footer: rgb(0x1e1916),
    border: rgb(0x4a3e37),
    button_border: rgb(0x4a3e37),
    accent: rgb(0xd97736),
    text: rgb(0xf5ede6),
    text_muted: rgb(0xc9a87c),
    text_label: rgb(0xc9a87c),
    text_title: rgb(0xf5ede6),
    icon: rgb(0xc9a87c),
    hover: rgb(0x352c27),
    active_indicator: rgb(0xd97736),
    checkbox: rgb(0xd97736),
    checkbox_border: rgb(0xb85e24),
    ruler: rgb(0x1e1916),
    ruler_text: rgb(0xc9a87c),
    ruler_line: rgb(0x4a3e37),
    // Chalk white at `0.32` and `0.09` over the blueprint canvas.
    grid_major: rgb(0x53749f),
    grid_minor: rgb(0x255592),
    compass: rgb(0xd97736),
    plan_ink: rgb(0xf5ede6),
    selection: rgb(0xd97736),
    on_selection: rgb(0x14110f),
    disabled_text: rgb(0x8a7663),
    shadow: Color32::from_black_alpha(110),
};

static ACTIVE: AtomicU8 = AtomicU8::new(0);
static EXCLUSIVE: Mutex<()> = Mutex::new(());

/// Takes exclusive use of the active theme for the caller.
///
/// The active theme is process-wide by design — every painter reads it instead
/// of being handed a palette — so a test that switches themes and then asserts
/// on the result has to take turns with the others. Holding this guard is that
/// turn.
pub fn exclusive() -> MutexGuard<'static, ()> {
    EXCLUSIVE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
/// The theme the window is currently wearing.
#[must_use]
pub fn current() -> AppTheme {
    AppTheme::from_tag(ACTIVE.load(Ordering::Relaxed))
}

/// Makes `theme` the theme every palette accessor reports from now on.
pub fn set_current(theme: AppTheme) {
    ACTIVE.store(theme.tag(), Ordering::Relaxed);
}

/// The palette of the [`current`] theme.
#[must_use]
pub fn palette() -> Palette {
    current().palette()
}

/// Mixes `from` towards `to`, which is how derived colours (bevels, ghosts,
/// pressed washes) stay legible in every theme instead of hard-coding a tint
/// that only works on light surfaces.
#[must_use]
pub fn mix(from: Color32, to: Color32, amount: f32) -> Color32 {
    let amount = amount.clamp(0.0, 1.0);
    let channel = |from: u8, to: u8| {
        (f32::from(from) + (f32::from(to) - f32::from(from)) * amount).round() as u8
    };
    Color32::from_rgba_unmultiplied(
        channel(from.r(), to.r()),
        channel(from.g(), to.g()),
        channel(from.b(), to.b()),
        channel(from.a(), to.a()),
    )
}

/// Corner radius of a main card, as an egui value.
#[must_use]
pub fn card_radius() -> CornerRadius {
    CornerRadius::same(Palette::CARD_RADIUS)
}

/// Corner radius of a ribbon button or menu item.
#[must_use]
pub fn button_radius() -> CornerRadius {
    CornerRadius::same(Palette::BUTTON_RADIUS)
}

/// Lays down the drop shadow and the rounded fill of one main card, before its
/// content is painted into it.
pub fn paint_card_background(painter: &Painter, rect: Rect, fill: Color32) {
    let palette = palette();
    let radius = card_radius();
    let shadow = Shadow {
        offset: [0, 2],
        blur: 6,
        spread: 0,
        color: palette.shadow,
    };
    painter.add(shadow.as_shape(rect, radius));
    painter.rect_filled(rect, radius, fill);
}

/// Painter the main cards trim and stroke themselves with.
///
/// The 3D viewport paints through a GPU callback, which covers anything drawn
/// beside it in the same layer, so the rounding has to be applied one layer up.
/// The layer sits below menus, tooltips and drag payloads, which all live in
/// [`Order::Foreground`] and above.
pub fn card_frame_painter(ui: &Ui) -> Painter {
    ui.ctx().layer_painter(LayerId::new(
        Order::Middle,
        Id::new("sh3d_main_card_frames"),
    ))
}

/// Closes a main card once its content has been painted: the square corners the
/// content just drew are trimmed back to the rounded silhouette, then the card
/// border is stroked on top.
///
/// The trim is what makes rounded cards work at all here. Card content — the
/// catalog list, the furniture table, the plan canvas — paints opaque
/// rectangles that egui clips rectangularly, so without it every card would
/// show four square shoulders poking out of its own rounding.
pub fn paint_card_frame(painter: &Painter, rect: Rect, outside: Color32) {
    // The trim reaches a point further in than the stroke's own rounding, so
    // the corner pixel of content inset inside the card is covered too instead
    // of surviving as a stray nub.
    trim_corners(
        painter,
        rect,
        f32::from(Palette::CARD_RADIUS) + 1.0,
        outside,
    );
    painter.rect_stroke(
        rect,
        card_radius(),
        Stroke::new(1.0, palette().border),
        StrokeKind::Inside,
    );
}

/// Paints the four regions between the square corners of `rect` and its rounded
/// silhouette with `outside`.
///
/// Each region is star-shaped around its own corner, so a triangle fan from the
/// corner to the arc covers it exactly with convex pieces egui can tessellate.
fn trim_corners(painter: &Painter, rect: Rect, radius: f32, outside: Color32) {
    /// Arc segments per corner. Eight is already smooth at an 8 px radius.
    const SEGMENTS: usize = 8;

    let radius = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
    if radius <= 0.0 {
        return;
    }
    let corners = [
        (rect.left_top(), 180.0_f32),
        (rect.right_top(), 270.0),
        (rect.right_bottom(), 0.0),
        (rect.left_bottom(), 90.0),
    ];
    for (corner, start) in corners {
        let center = pos2(
            corner.x
                + if corner.x == rect.left() {
                    radius
                } else {
                    -radius
                },
            corner.y
                + if corner.y == rect.top() {
                    radius
                } else {
                    -radius
                },
        );
        let mut previous = None;
        for segment in 0..=SEGMENTS {
            let angle = (start + 90.0 * segment as f32 / SEGMENTS as f32).to_radians();
            let point = center + vec2(angle.cos(), angle.sin()) * radius;
            if let Some(previous) = previous {
                painter.add(Shape::convex_polygon(
                    vec![corner, previous, point],
                    outside,
                    Stroke::NONE,
                ));
            }
            previous = Some(point);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(color: Color32) -> f32 {
        let channel = |value: u8| {
            let value = f32::from(value) / 255.0;
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
    }

    fn contrast_ratio(foreground: Color32, background: Color32) -> f32 {
        let (first, second) = (
            relative_luminance(foreground),
            relative_luminance(background),
        );
        let (lighter, darker) = if first >= second {
            (first, second)
        } else {
            (second, first)
        };
        (lighter + 0.05) / (darker + 0.05)
    }

    #[test]
    fn the_toggle_cycles_through_every_theme_once() {
        let mut theme = AppTheme::Light;
        let mut seen = Vec::new();
        for _ in AppTheme::ALL {
            seen.push(theme);
            theme = theme.next();
        }
        assert_eq!(theme, AppTheme::Light, "the cycle must close");
        assert_eq!(seen, AppTheme::ALL);
    }

    #[test]
    fn every_theme_round_trips_through_its_persisted_key() {
        for theme in AppTheme::ALL {
            assert_eq!(AppTheme::from_key(theme.key()), theme);
            assert_eq!(AppTheme::from_key(&theme.key().to_uppercase()), theme);
        }
        assert_eq!(AppTheme::from_key("nonsense"), AppTheme::Light);
    }

    #[test]
    fn light_theme_matches_the_reference_mock_variables() {
        let light = AppTheme::Light.palette();
        assert_eq!(light.window, Color32::from_rgb(0xee, 0xf1, 0xf5));
        assert_eq!(light.sidebar, Color32::WHITE);
        assert_eq!(light.border, Color32::from_rgb(0xd8, 0xdd, 0xe3));
        assert_eq!(light.text, Color32::from_rgb(0x33, 0x33, 0x33));
    }

    #[test]
    fn cowboy_theme_keeps_its_blueprint_canvas_and_copper_accent() {
        let cowboy = AppTheme::Cowboy.palette();
        assert_eq!(cowboy.editor, Color32::from_rgb(0x1b, 0x4f, 0x8d));
        assert_eq!(cowboy.accent, Color32::from_rgb(0xd9, 0x77, 0x36));
        assert_eq!(cowboy.compass, cowboy.accent);
        assert!(AppTheme::Cowboy.is_blueprint());
    }

    #[test]
    fn every_theme_keeps_readable_text_on_its_own_surfaces() {
        for theme in AppTheme::ALL {
            let palette = theme.palette();
            for (foreground, background, what) in [
                (palette.text, palette.sidebar, "body text on the sidebar"),
                (palette.text, palette.window, "body text on the header"),
                (palette.text, palette.button, "label on a button"),
                (palette.text_title, palette.sidebar, "title on the sidebar"),
                (
                    palette.on_selection,
                    palette.selection,
                    "text on a selected row",
                ),
                (palette.plan_ink, palette.editor, "plan ink on the canvas"),
            ] {
                let ratio = contrast_ratio(foreground, background);
                assert!(
                    ratio >= 4.5,
                    "{what} in the {} theme is only {ratio:.2}:1",
                    theme.label()
                );
            }
        }
    }

    #[test]
    fn grid_lines_stay_visible_but_never_shout_over_the_canvas() {
        for theme in AppTheme::ALL {
            let palette = theme.palette();
            let major = contrast_ratio(palette.grid_major, palette.editor);
            let minor = contrast_ratio(palette.grid_minor, palette.editor);
            assert!(
                major > minor,
                "the major grid must read stronger than the minor one in the {} theme",
                theme.label()
            );
            assert!(
                minor > 1.0,
                "the minor grid vanishes in the {} theme",
                theme.label()
            );
            assert!(
                major < contrast_ratio(palette.plan_ink, palette.editor),
                "the grid must stay behind the plan ink in the {} theme",
                theme.label()
            );
        }
    }

    #[test]
    fn a_card_frame_trims_its_corners_and_strokes_its_border() {
        let _exclusive = exclusive();
        set_current(AppTheme::Light);
        let outside = Color32::from_rgb(1, 2, 3);
        let rect = eframe::egui::Rect::from_min_size(pos2(10.0, 10.0), vec2(200.0, 120.0));
        let context = eframe::egui::Context::default();
        let output = context.run_ui(eframe::egui::RawInput::default(), |ui| {
            // Content that squares off the card's corners, exactly what the
            // catalog list and the plan canvas do.
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, Color32::WHITE);
            paint_card_frame(ui.painter(), rect, outside);
        });

        let trims = output
            .shapes
            .iter()
            .filter(|clipped| match &clipped.shape {
                Shape::Path(path) => path.fill == outside,
                _ => false,
            })
            .count();
        assert_eq!(trims, 4 * 8, "each of the four corners needs its own fan");

        let border = output.shapes.iter().any(|clipped| match &clipped.shape {
            Shape::Rect(shape) => {
                shape.rect == rect
                    && shape.corner_radius == card_radius()
                    && shape.stroke.color == palette().border
            }
            _ => false,
        });
        assert!(border, "the card border must be stroked over the trim");
    }

    #[test]
    fn a_card_frame_on_a_tiny_rectangle_never_trims_more_than_half_of_it() {
        let outside = Color32::from_rgb(1, 2, 3);
        let context = eframe::egui::Context::default();
        for size in [vec2(0.0, 0.0), vec2(3.0, 40.0), vec2(40.0, 3.0)] {
            let rect = eframe::egui::Rect::from_min_size(pos2(0.0, 0.0), size);
            let output = context.run_ui(eframe::egui::RawInput::default(), |ui| {
                paint_card_frame(ui.painter(), rect, outside);
            });
            for clipped in &output.shapes {
                if let Shape::Path(path) = &clipped.shape
                    && path.fill == outside
                {
                    for point in &path.points {
                        assert!(
                            rect.expand(0.5).contains(*point),
                            "the trim of a {size:?} card escaped it at {point:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_active_theme_is_readable_from_anywhere() {
        let _exclusive = exclusive();
        set_current(AppTheme::Cowboy);
        assert_eq!(current(), AppTheme::Cowboy);
        assert_eq!(palette(), AppTheme::Cowboy.palette());
        set_current(AppTheme::Light);
        assert_eq!(palette(), AppTheme::Light.palette());
    }

    #[test]
    fn mixing_walks_from_one_colour_to_the_other() {
        let black = Color32::BLACK;
        let white = Color32::WHITE;
        assert_eq!(mix(black, white, 0.0), black);
        assert_eq!(mix(black, white, 1.0), white);
        assert_eq!(mix(black, white, 2.0), white, "the amount is clamped");
        assert_eq!(mix(black, white, 0.5), Color32::from_rgb(128, 128, 128));
    }
}
