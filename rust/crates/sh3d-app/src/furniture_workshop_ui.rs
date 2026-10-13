//! The Furniture Workshop window.
//!
//! [`crate::furniture_workshop`] owns the workshop state and its background
//! jobs; this module only draws it. The window is laid out as one pipeline,
//! left to right: choose and set up the AI model, prepare the photos in a large
//! zoomable viewer, check the generated 3D model, then name it and add it to
//! the Furniture Catalog. A stepper across the top shows where every step
//! stands, and a banner below it always says what is running right now.
//!
//! Everything the window can't do by itself (file pickers, catalog imports,
//! confirmation prompts) is returned to the application as a
//! [`WorkshopAction`].

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Layout, Margin,
    PointerButton, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, TextureHandle, Ui,
    UiBuilder, Vec2, pos2, vec2,
};
use sh3d_workshop::{BackendKind, SourceImage, ViewRole};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crate::dialog_theme;
use crate::furniture_workshop::{
    self, ActivityKind, ExportStage, FurnitureWorkshopController, JobKind, MAX_PHOTOS,
    PipelineStatus, PipelineStep, StepState, format_bytes, format_duration,
};

/// What the window asks the application to do on its behalf.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkshopAction {
    /// Open the photo picker, lowering this viewport while it is shown.
    PickPhotos(egui::ViewportId),
    /// Photos dropped onto the window.
    AddPhotoPaths(Vec<PathBuf>),
    /// Download and install the selected local AI model.
    InstallModels,
    StartServer,
    StopServer,
    /// Prepare cutouts or generate the model, whichever comes next.
    Generate,
    Cancel,
    /// Convert, package and import the generated model.
    AddToFurniture,
    /// Choose a replacement texture for the material at this index.
    PickTexture(usize),
    ShowInFolder(PathBuf),
    /// Save the original generated GLB somewhere the user chooses.
    SaveGlb,
}

// -- palette ---------------------------------------------------------------

/// Colors of the workshop, derived from the application's active theme so
/// the window wears the same Light, Dark or Cowboy look as the main window.
mod ink {
    use crate::theme::{self, AppTheme};
    use eframe::egui::Color32;

    fn pick(light: Color32, dark: Color32, cowboy: Color32) -> Color32 {
        match theme::current() {
            AppTheme::Light => light,
            AppTheme::Dark => dark,
            AppTheme::Cowboy => cowboy,
        }
    }

    /// Window background, behind the cards.
    pub fn background() -> Color32 {
        theme::palette().window
    }
    pub fn card() -> Color32 {
        theme::palette().panel
    }
    pub fn card_selected() -> Color32 {
        theme::mix(card(), accent(), pick_amount(0.07, 0.08, 0.14))
    }
    fn pick_amount(light: f32, dark: f32, cowboy: f32) -> f32 {
        match theme::current() {
            AppTheme::Light => light,
            AppTheme::Dark => dark,
            AppTheme::Cowboy => cowboy,
        }
    }
    pub fn border() -> Color32 {
        theme::palette().border
    }
    pub fn field_border() -> Color32 {
        theme::palette().button_border
    }
    pub fn text() -> Color32 {
        theme::palette().text
    }
    pub fn title() -> Color32 {
        theme::palette().text_title
    }
    pub fn label() -> Color32 {
        theme::palette().text
    }
    pub fn muted() -> Color32 {
        theme::palette().text_muted
    }
    pub fn disabled() -> Color32 {
        theme::palette().disabled_text
    }
    /// Highlight of the active theme. The Light and Dark themes have no hue
    /// of their own, so they highlight in their strongest ink, like their
    /// selected ribbon buttons: near-black on Light, near-white on Dark.
    pub fn accent() -> Color32 {
        pick(
            Color32::from_rgb(0x24, 0x29, 0x2f),
            Color32::from_rgb(0xe6, 0xe6, 0xe6),
            theme::palette().accent,
        )
    }
    /// Text and marks drawn on an accent fill.
    pub fn on_accent() -> Color32 {
        pick(
            Color32::WHITE,
            Color32::from_rgb(0x11, 0x11, 0x11),
            theme::palette().on_selection,
        )
    }
    /// Border of a hovered or focused control.
    pub fn hover_border() -> Color32 {
        pick(
            Color32::from_rgb(0x8c, 0x95, 0x9f),
            Color32::from_rgb(0x6a, 0x6a, 0x6a),
            theme::palette().accent,
        )
    }
    /// Fill behind selected items and selected text.
    pub fn selection() -> Color32 {
        pick(
            Color32::from_rgb(0xd0, 0xd6, 0xdc),
            Color32::from_rgb(0x4a, 0x4a, 0x4a),
            theme::palette().selection,
        )
    }
    /// Text on a [`selection`] fill.
    pub fn on_selection() -> Color32 {
        pick(
            Color32::from_rgb(0x11, 0x11, 0x11),
            Color32::WHITE,
            theme::palette().on_selection,
        )
    }
    /// Text on a [`crop`] fill.
    pub fn on_crop() -> Color32 {
        pick(
            Color32::from_rgb(0x11, 0x11, 0x11),
            Color32::from_rgb(0x11, 0x11, 0x11),
            theme::palette().on_selection,
        )
    }
    /// Marks drawn on a filled status circle (success, error, warning).
    pub fn on_status() -> Color32 {
        pick(
            Color32::WHITE,
            Color32::from_rgb(0x11, 0x11, 0x11),
            theme::palette().on_selection,
        )
    }
    /// Crop frame and handles over the dark photo canvas.
    pub fn crop() -> Color32 {
        pick(
            Color32::from_rgb(0xf0, 0xf0, 0xf0),
            Color32::from_rgb(0xf0, 0xf0, 0xf0),
            theme::palette().accent,
        )
    }
    pub fn success() -> Color32 {
        pick(
            Color32::from_rgb(0x10, 0x7c, 0x10),
            Color32::from_rgb(0x6c, 0xcb, 0x5f),
            Color32::from_rgb(0x9c, 0xc4, 0x6a),
        )
    }
    pub fn warning() -> Color32 {
        pick(
            Color32::from_rgb(0xb3, 0x6b, 0x00),
            Color32::from_rgb(0xe8, 0xa8, 0x3c),
            Color32::from_rgb(0xf0, 0xb4, 0x50),
        )
    }
    pub fn error() -> Color32 {
        pick(
            Color32::from_rgb(0xc4, 0x2b, 0x1c),
            Color32::from_rgb(0xff, 0x7b, 0x6e),
            Color32::from_rgb(0xff, 0x84, 0x6b),
        )
    }
    pub fn success_background() -> Color32 {
        theme::mix(card(), success(), 0.12)
    }
    pub fn warning_background() -> Color32 {
        theme::mix(card(), warning(), 0.14)
    }
    pub fn error_background() -> Color32 {
        theme::mix(card(), error(), 0.12)
    }
    /// Backdrop of the photo canvas: always dark, so photos read well, but
    /// tinted by the theme.
    pub fn canvas() -> Color32 {
        pick(
            Color32::from_rgb(0x26, 0x28, 0x2c),
            Color32::from_rgb(0x0c, 0x0c, 0x0c),
            Color32::from_rgb(0x10, 0x0d, 0x0b),
        )
    }
    pub fn canvas_text() -> Color32 {
        pick(
            Color32::from_rgb(0xd6, 0xd8, 0xdc),
            Color32::from_rgb(0xcc, 0xcc, 0xcc),
            theme::palette().text,
        )
    }
    /// Backdrop of the 3D model preview.
    pub fn viewport() -> Color32 {
        let palette = theme::palette();
        theme::mix(palette.window, palette.input, 0.5)
    }
}

/// Frames over which a title bar theme change is sent to a window.
const TITLE_BAR_THEME_REPEATS: u8 = 20;
const WORKSHOP_WINDOW_ID: &str = "furniture_workshop_window";
const VIEWER_WINDOW_ID: &str = "furniture_workshop_photo_viewer";

fn title_bar_theme_key(viewport: egui::ViewportId) -> Id {
    Id::new("workshop_title_bar_theme").with(viewport)
}

/// Makes the next opening of the window tint its title bar again.
fn forget_title_bar_theme(ctx: &egui::Context, window: &str) {
    let key = title_bar_theme_key(egui::ViewportId(Id::new(window)));
    ctx.data_mut(|data| data.remove::<(bool, u8)>(key));
}

/// Dialog metrics with the active theme's colors, for the workshop and its
/// photo viewer.
fn apply_theme(ui: &mut Ui) {
    dialog_theme::apply(ui);
    let palette = crate::theme::palette();
    let dark = crate::theme::current().is_dark();
    let system = if dark {
        egui::SystemTheme::Dark
    } else {
        egui::SystemTheme::Light
    };
    // Tint the native title bar to match. The first frames of a new window can
    // drop the command, so it is repeated for a short while after a change.
    let key = title_bar_theme_key(ui.ctx().viewport_id());
    let (last, sent) = ui
        .ctx()
        .data(|data| data.get_temp::<(bool, u8)>(key))
        .unwrap_or((!dark, 0));
    let sent = if last == dark { sent } else { 0 };
    if sent < TITLE_BAR_THEME_REPEATS {
        ui.ctx()
            .data_mut(|data| data.insert_temp(key, (dark, sent + 1)));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::SetTheme(system));
    }
    let visuals = &mut ui.style_mut().visuals;
    visuals.dark_mode = dark;
    visuals.panel_fill = ink::background();
    visuals.window_fill = palette.panel;
    visuals.window_stroke = Stroke::new(1.0, palette.border);
    visuals.faint_bg_color = crate::theme::mix(palette.panel, palette.window, 0.5);
    visuals.extreme_bg_color = palette.input;
    visuals.text_edit_bg_color = Some(palette.input);
    visuals.code_bg_color = palette.input;
    visuals.weak_text_color = Some(palette.disabled_text);
    visuals.override_text_color = None;
    visuals.selection.bg_fill = ink::selection();
    visuals.selection.stroke = Stroke::new(1.0, ink::on_selection());
    visuals.hyperlink_color = ink::accent();
    visuals.warn_fg_color = ink::warning();
    visuals.error_fg_color = ink::error();
    visuals.window_shadow.color = palette.shadow;
    visuals.popup_shadow.color = palette.shadow;

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = palette.panel;
    widgets.noninteractive.weak_bg_fill = palette.panel;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.border);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text);

    widgets.inactive.bg_fill = palette.input;
    widgets.inactive.weak_bg_fill = palette.button;
    widgets.inactive.bg_stroke = Stroke::new(1.0, palette.button_border);
    widgets.inactive.fg_stroke = Stroke::new(1.0, palette.text);

    widgets.hovered.bg_fill = palette.button_hovered;
    widgets.hovered.weak_bg_fill = palette.button_hovered;
    widgets.hovered.bg_stroke = Stroke::new(1.0, ink::hover_border());
    widgets.hovered.fg_stroke = Stroke::new(1.0, palette.text_title);

    widgets.active.bg_fill = palette.button_active;
    widgets.active.weak_bg_fill = palette.button_active;
    widgets.active.bg_stroke = Stroke::new(1.0, ink::accent());
    widgets.active.fg_stroke = Stroke::new(1.0, palette.text_title);

    widgets.open.bg_fill = palette.button_hovered;
    widgets.open.weak_bg_fill = palette.button_hovered;
    widgets.open.bg_stroke = Stroke::new(1.0, palette.button_border);
    widgets.open.fg_stroke = Stroke::new(1.0, palette.text);
}

/// A regular push button in the active theme.
fn themed_button(ui: &mut Ui, text: impl Into<String>) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text.into()).color(ink::text()))
            .min_size(vec2(0.0, dialog_theme::BUTTON_HEIGHT))
            .corner_radius(CornerRadius::same(4)),
    )
}

/// The accent-filled main action of a card, `width` wide.
fn themed_primary_button(ui: &mut Ui, width: f32, text: impl Into<String>) -> egui::Response {
    let enabled = ui.is_enabled();
    let accent = ink::accent();
    let hovered = crate::theme::mix(accent, ink::card(), 0.15);
    let pressed = crate::theme::mix(accent, ink::card(), 0.3);
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = accent;
        widgets.inactive.bg_stroke = Stroke::new(1.0, accent);
        widgets.hovered.weak_bg_fill = hovered;
        widgets.hovered.bg_stroke = Stroke::new(1.0, accent);
        widgets.active.weak_bg_fill = pressed;
        widgets.active.bg_stroke = Stroke::new(1.0, accent);
        let color = if enabled {
            ink::on_accent()
        } else {
            ink::on_accent().gamma_multiply(0.8)
        };
        ui.add(
            egui::Button::new(RichText::new(text.into()).color(color))
                .min_size(vec2(width, dialog_theme::BUTTON_HEIGHT))
                .corner_radius(CornerRadius::same(4)),
        )
    })
    .inner
}

/// A checkbox in the active theme.
fn themed_checkbox(ui: &mut Ui, checked: &mut bool, text: impl Into<String>) -> egui::Response {
    let enabled = ui.is_enabled();
    let text_color = if enabled {
        ink::label()
    } else {
        ink::disabled()
    };
    let galley = ui.painter().layout_no_wrap(
        text.into(),
        FontId::proportional(dialog_theme::FONT_SIZE),
        text_color,
    );
    let box_size = 13.0;
    let spacing = if galley.size().x > 0.0 { 6.0 } else { 0.0 };
    let desired = vec2(
        box_size + spacing + galley.size().x,
        dialog_theme::CONTROL_ROW_HEIGHT.max(galley.size().y),
    );
    let (rect, mut response) = ui.allocate_exact_size(
        desired,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if response.clicked() {
        *checked = !*checked;
        response.mark_changed();
    }
    let palette = crate::theme::palette();
    let box_rect = Rect::from_min_size(
        pos2(rect.left(), rect.center().y - box_size / 2.0),
        Vec2::splat(box_size),
    );
    let (fill, stroke) = if *checked {
        (ink::accent(), ink::accent())
    } else if response.hovered() {
        (palette.input, ink::hover_border())
    } else {
        (palette.input, palette.button_border)
    };
    let painter = ui.painter();
    painter.rect_filled(box_rect, CornerRadius::same(2), fill);
    painter.rect_stroke(
        box_rect,
        CornerRadius::same(2),
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    if *checked {
        let center = box_rect.center();
        painter.add(Shape::line(
            vec![
                pos2(center.x - 3.4, center.y + 0.2),
                pos2(center.x - 1.0, center.y + 2.8),
                pos2(center.x + 3.6, center.y - 2.8),
            ],
            Stroke::new(1.6, ink::on_accent()),
        ));
    }
    painter.galley(
        pos2(
            box_rect.right() + spacing,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        text_color,
    );
    response
}

const LEFT_WIDTH: f32 = 300.0;
const LEFT_MIN_WIDTH: f32 = 236.0;
const RIGHT_WIDTH: f32 = 330.0;
const RIGHT_MIN_WIDTH: f32 = 256.0;
const COLUMN_GAP: f32 = 12.0;
const ACTIVITY_HEIGHT: f32 = 150.0;
const THUMBNAIL_SIDE: u32 = 256;
const FULL_IMAGE_LIMIT: usize = 4096;
/// How long the preview stays at reduced resolution after an interaction.
const PREVIEW_SETTLE: Duration = Duration::from_millis(220);
const IMAGE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "webp", "avif", "gif", "bmp", "tif"];

// -- image view ------------------------------------------------------------

/// Zoom and pan of an image shown in a canvas.
///
/// `zoom` is relative to the size that fits the whole image in the canvas, so
/// `1.0` always means "fit", whatever the canvas and image sizes are. `pan` is
/// the offset of the image center from the canvas center, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageView {
    pub zoom: f32,
    pub pan: Vec2,
}

impl Default for ImageView {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

impl ImageView {
    /// Scale that fits an image of `image` pixels into `canvas`, with a margin.
    #[must_use]
    pub fn fit_scale(canvas: Vec2, image: Vec2) -> f32 {
        if image.x <= 0.0 || image.y <= 0.0 {
            return 1.0;
        }
        let available = (canvas - Vec2::splat(24.0)).max(Vec2::splat(16.0));
        (available.x / image.x).min(available.y / image.y)
    }

    /// Largest zoom, allowing at least 16 screen points per image pixel.
    #[must_use]
    pub fn max_zoom(fit_scale: f32) -> f32 {
        (16.0 / fit_scale.max(1e-3)).max(4.0)
    }

    pub const MIN_ZOOM: f32 = 0.2;

    /// The screen rectangle the image occupies.
    #[must_use]
    pub fn image_rect(&self, canvas: Rect, image: Vec2) -> Rect {
        let scale = Self::fit_scale(canvas.size(), image) * self.zoom;
        Rect::from_center_size(canvas.center() + self.pan, image * scale)
    }

    /// Zooms by `factor`, keeping the image point under `anchor` fixed.
    /// `anchor` is relative to the canvas center.
    pub fn zoom_by(&mut self, factor: f32, anchor: Vec2, fit_scale: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let zoom = (self.zoom * factor).clamp(Self::MIN_ZOOM, Self::max_zoom(fit_scale));
        let applied = zoom / self.zoom;
        self.pan = anchor - (anchor - self.pan) * applied;
        self.zoom = zoom;
    }

    /// Zooms so one image pixel covers one screen point.
    pub fn actual_size(&mut self, fit_scale: f32) {
        self.zoom = (1.0 / fit_scale.max(1e-3)).clamp(Self::MIN_ZOOM, Self::max_zoom(fit_scale));
        self.pan = Vec2::ZERO;
    }

    /// Keeps at least a margin of the image inside the canvas.
    pub fn clamp_pan(&mut self, canvas: Vec2, image_on_screen: Vec2) {
        let limit = ((canvas + image_on_screen) * 0.5 - Vec2::splat(48.0)).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-limit, limit);
    }
}

// -- crop geometry ---------------------------------------------------------

/// The part of a crop rectangle under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropHandle {
    Move,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    /// Draw a fresh rectangle.
    New,
}

impl CropHandle {
    #[must_use]
    pub fn cursor(self) -> CursorIcon {
        match self {
            Self::Move => CursorIcon::Move,
            Self::Left | Self::Right => CursorIcon::ResizeHorizontal,
            Self::Top | Self::Bottom => CursorIcon::ResizeVertical,
            Self::TopLeft | Self::BottomRight => CursorIcon::ResizeNwSe,
            Self::TopRight | Self::BottomLeft => CursorIcon::ResizeNeSw,
            Self::New => CursorIcon::Crosshair,
        }
    }
}

/// Finds which handle of the on-screen crop `rect` is at `pointer`.
///
/// Corners win over edges and edges over the interior, so small crops can
/// still be resized. Outside the rectangle a new one is drawn.
#[must_use]
pub fn hit_crop_handle(rect: Rect, pointer: Pos2, tolerance: f32) -> CropHandle {
    let near = |a: f32, b: f32| (a - b).abs() <= tolerance;
    let within_x = pointer.x >= rect.left() - tolerance && pointer.x <= rect.right() + tolerance;
    let within_y = pointer.y >= rect.top() - tolerance && pointer.y <= rect.bottom() + tolerance;
    let left = near(pointer.x, rect.left());
    let right = near(pointer.x, rect.right()) && !left;
    let top = near(pointer.y, rect.top());
    let bottom = near(pointer.y, rect.bottom()) && !top;
    match (left, right, top, bottom) {
        (true, _, true, _) => CropHandle::TopLeft,
        (_, true, true, _) => CropHandle::TopRight,
        (true, _, _, true) => CropHandle::BottomLeft,
        (_, true, _, true) => CropHandle::BottomRight,
        (true, ..) if within_y => CropHandle::Left,
        (_, true, ..) if within_y => CropHandle::Right,
        (_, _, true, _) if within_x => CropHandle::Top,
        (.., true) if within_x => CropHandle::Bottom,
        _ if rect.contains(pointer) => CropHandle::Move,
        _ => CropHandle::New,
    }
}

/// Applies a drag from `anchor` to `current` (both normalized image
/// coordinates) to the crop that was in place when the drag started.
///
/// The result is ordered and kept inside the image; it may be degenerate while
/// a new rectangle is still being drawn.
#[must_use]
pub fn drag_crop(handle: CropHandle, start: [f32; 4], anchor: Pos2, current: Pos2) -> [f32; 4] {
    let current = pos2(current.x.clamp(0.0, 1.0), current.y.clamp(0.0, 1.0));
    let [mut left, mut top, mut right, mut bottom] = start;
    match handle {
        CropHandle::New => {
            let anchor = pos2(anchor.x.clamp(0.0, 1.0), anchor.y.clamp(0.0, 1.0));
            return [
                anchor.x.min(current.x),
                anchor.y.min(current.y),
                anchor.x.max(current.x),
                anchor.y.max(current.y),
            ];
        }
        CropHandle::Move => {
            let width = right - left;
            let height = bottom - top;
            let dx = (current.x - anchor.x).clamp(-left, 1.0 - right);
            let dy = (current.y - anchor.y).clamp(-top, 1.0 - bottom);
            left += dx;
            top += dy;
            return [left, top, left + width, top + height];
        }
        CropHandle::Left => left = current.x,
        CropHandle::Right => right = current.x,
        CropHandle::Top => top = current.y,
        CropHandle::Bottom => bottom = current.y,
        CropHandle::TopLeft => (left, top) = (current.x, current.y),
        CropHandle::TopRight => (right, top) = (current.x, current.y),
        CropHandle::BottomLeft => (left, bottom) = (current.x, current.y),
        CropHandle::BottomRight => (right, bottom) = (current.x, current.y),
    }
    [
        left.min(right),
        top.min(bottom),
        left.max(right),
        top.max(bottom),
    ]
}

// -- decoded image cache ---------------------------------------------------

/// Identifies photo bytes without hashing megabytes every frame.
type ImageKey = (usize, usize);

fn image_key(bytes: &[u8]) -> ImageKey {
    (bytes.as_ptr() as usize, bytes.len())
}

enum CachedImage {
    Loading,
    Ready {
        full: TextureHandle,
        thumbnail: TextureHandle,
        /// Original size in pixels.
        size: [u32; 2],
    },
    Failed(String),
}

struct DecodedImage {
    key: ImageKey,
    result: Result<(egui::ColorImage, egui::ColorImage, [u32; 2]), String>,
}

/// Decodes photos and cutouts on a worker and keeps their textures.
struct ImageCache {
    entries: HashMap<ImageKey, CachedImage>,
    sender: Sender<DecodedImage>,
    receiver: Receiver<DecodedImage>,
}

impl ImageCache {
    fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            entries: HashMap::new(),
            sender,
            receiver,
        }
    }

    /// Uploads finished decodes. Returns true while any decode is pending.
    fn poll(&mut self, ctx: &egui::Context) -> bool {
        while let Ok(decoded) = self.receiver.try_recv() {
            if !self.entries.contains_key(&decoded.key) {
                continue;
            }
            let entry = match decoded.result {
                Ok((full, thumbnail, size)) => CachedImage::Ready {
                    full: ctx.load_texture(
                        format!("workshop-image-{}-{}", decoded.key.0, decoded.key.1),
                        full,
                        egui::TextureOptions::LINEAR,
                    ),
                    thumbnail: ctx.load_texture(
                        format!("workshop-thumb-{}-{}", decoded.key.0, decoded.key.1),
                        thumbnail,
                        egui::TextureOptions::LINEAR,
                    ),
                    size,
                },
                Err(message) => CachedImage::Failed(message),
            };
            self.entries.insert(decoded.key, entry);
        }
        self.entries
            .values()
            .any(|entry| matches!(entry, CachedImage::Loading))
    }

    fn get(&mut self, ctx: &egui::Context, image: &SourceImage) -> &CachedImage {
        let key = image_key(&image.bytes);
        if !self.entries.contains_key(&key) {
            let bytes = image.bytes.clone();
            let sender = self.sender.clone();
            let limit = ctx
                .input(|input| input.max_texture_side)
                .min(FULL_IMAGE_LIMIT) as u32;
            let repaint = ctx.clone();
            let spawned = thread::Builder::new()
                .name("sh3d-workshop-thumbnail".to_owned())
                .spawn(move || {
                    let result = decode_for_display(&bytes, limit);
                    let _ = sender.send(DecodedImage { key, result });
                    repaint.request_repaint_of(egui::ViewportId::ROOT);
                });
            let entry = match spawned {
                Ok(_) => CachedImage::Loading,
                Err(error) => CachedImage::Failed(error.to_string()),
            };
            self.entries.insert(key, entry);
        }
        &self.entries[&key]
    }

    /// Drops textures of photos and cutouts the workshop no longer holds.
    fn retain(&mut self, live: &HashSet<ImageKey>) {
        self.entries.retain(|key, _| live.contains(key));
    }
}

fn decode_for_display(
    bytes: &[u8],
    limit: u32,
) -> Result<(egui::ColorImage, egui::ColorImage, [u32; 2]), String> {
    let decoded = image::load_from_memory(bytes).map_err(|error| error.to_string())?;
    let size = [decoded.width(), decoded.height()];
    let full = if size[0] > limit || size[1] > limit {
        decoded.resize(limit, limit, image::imageops::FilterType::Triangle)
    } else {
        decoded.clone()
    };
    let thumbnail = decoded.thumbnail(THUMBNAIL_SIDE, THUMBNAIL_SIDE);
    let to_color = |image: image::DynamicImage| {
        let rgba = image.to_rgba8();
        egui::ColorImage::from_rgba_unmultiplied(
            [rgba.width() as usize, rgba.height() as usize],
            rgba.as_raw(),
        )
    };
    Ok((to_color(full), to_color(thumbnail), size))
}

// -- window state ----------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CenterTab {
    Photos,
    Model,
    Info,
}

/// What a primary-button drag on the photo does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Crop,
    Pan,
}

/// Which version of a photo the viewer shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer {
    Original,
    Cutout,
}

#[derive(Clone, Copy, Debug)]
struct CropDrag {
    photo: usize,
    handle: CropHandle,
    start: [f32; 4],
    anchor: Pos2,
}

/// One zoomable photo canvas: the one in the window and the large viewer
/// each keep their own zoom.
#[derive(Default)]
struct PhotoCanvas {
    view: ImageView,
    crop_drag: Option<CropDrag>,
    /// The photo and layer the view was last fitted to.
    showing: Option<(usize, bool)>,
    /// Screen points per image pixel in the last frame.
    last_scale: f32,
    /// A zoom request from the overlay, applied in the next frame.
    pending: Option<ViewCommand>,
}

/// The Furniture Workshop window and everything it remembers between frames.
pub struct WorkshopWindow {
    pub open: bool,
    tab: CenterTab,
    tool: Tool,
    layer: Layer,
    selected: usize,
    canvas: PhotoCanvas,
    viewer_open: bool,
    viewer: PhotoCanvas,
    show_activity: bool,
    cache: ImageCache,
    preview_texture: Option<TextureHandle>,
    preview_interaction: Option<Instant>,
    last_job: Option<JobKind>,
    had_cutouts: bool,
    last_model_bytes: usize,
    /// Heights of the pinned column footers, measured in the last frame.
    left_footer: f32,
    right_footer: f32,
}

impl Default for WorkshopWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkshopWindow {
    #[must_use]
    pub fn new() -> Self {
        Self {
            open: true,
            tab: CenterTab::Photos,
            tool: Tool::Crop,
            layer: Layer::Original,
            selected: 0,
            canvas: PhotoCanvas::default(),
            viewer_open: false,
            viewer: PhotoCanvas::default(),
            show_activity: false,
            cache: ImageCache::new(),
            preview_texture: None,
            preview_interaction: None,
            last_job: None,
            had_cutouts: false,
            last_model_bytes: 0,
            left_footer: 80.0,
            right_footer: 170.0,
        }
    }

    /// Draws the window and returns what the application has to do.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        controller: &mut FurnitureWorkshopController,
        categories: &[String],
    ) -> Vec<WorkshopAction> {
        let mut actions = Vec::new();
        if !self.open {
            self.viewer_open = false;
            forget_title_bar_theme(ctx, WORKSHOP_WINDOW_ID);
            forget_title_bar_theme(ctx, VIEWER_WINDOW_ID);
            return actions;
        }
        self.follow_state(controller);
        self.cache.poll(ctx);

        let mut open = self.open;
        dialog_theme::window("Furniture Workshop")
            .fill(ink::background())
            .id(Id::new(WORKSHOP_WINDOW_ID))
            .open(&mut open)
            .resizable(true)
            .default_size([1180.0, 760.0])
            .min_size([980.0, 640.0])
            .show(ctx, |ui| {
                apply_theme(ui);
                let full = ui.available_rect_before_wrap();
                let mut body = ui.new_child(
                    UiBuilder::new()
                        .id_salt("workshop_body")
                        .max_rect(full)
                        .layout(Layout::top_down(Align::Min)),
                );
                self.body(&mut body, controller, categories, &mut actions);
                // The dialog height follows its content, so claiming exactly
                // the available area is what lets the user resize the window.
                ui.advance_cursor_after_rect(full);
            });
        self.open = open;
        if self.open && self.viewer_open {
            self.show_viewer(ctx, controller, &mut actions);
        }

        let live = controller
            .photos()
            .iter()
            .chain(controller.prepared_photos().unwrap_or_default())
            .map(|photo| image_key(&photo.bytes))
            .collect::<HashSet<_>>();
        self.cache.retain(&live);
        if controller
            .pipeline()
            .iter()
            .any(|status| status.state.is_running())
        {
            ctx.request_repaint_after_for(Duration::from_millis(50), egui::ViewportId::ROOT);
        }
        actions
    }

    /// Follows the workshop from step to step so the relevant view is shown.
    fn follow_state(&mut self, controller: &FurnitureWorkshopController) {
        let job = controller.job_kind();
        if job != self.last_job {
            if job == Some(JobKind::Generation) {
                self.tab = CenterTab::Model;
            }
            self.last_job = job;
        }
        let has_cutouts = controller.prepared_photos().is_some();
        if has_cutouts && !self.had_cutouts {
            self.tab = CenterTab::Photos;
            self.layer = Layer::Cutout;
        }
        if !has_cutouts && self.layer == Layer::Cutout {
            self.layer = Layer::Original;
        }
        self.had_cutouts = has_cutouts;
        let model_bytes = controller.generated_glb_bytes();
        if model_bytes != self.last_model_bytes {
            if controller.asset().is_some() {
                self.tab = CenterTab::Model;
            }
            self.last_model_bytes = model_bytes;
        }
        let photos = controller.photos().len();
        if self.selected >= photos {
            self.selected = photos.saturating_sub(1);
        }
    }

    fn body(
        &mut self,
        ui: &mut Ui,
        controller: &mut FurnitureWorkshopController,
        categories: &[String],
        actions: &mut Vec<WorkshopAction>,
    ) {
        let pipeline = controller.pipeline();
        stepper(ui, &pipeline);
        ui.add_space(8.0);
        self.status_row(ui, controller, &pipeline, actions);
        if let Some(error) = controller.error.clone() {
            ui.add_space(6.0);
            if error_strip(ui, &error) {
                controller.error = None;
            }
        }
        ui.add_space(10.0);

        let mut rest = ui.available_rect_before_wrap();
        if self.show_activity {
            let drawer =
                Rect::from_min_max(pos2(rest.left(), rest.bottom() - ACTIVITY_HEIGHT), rest.max);
            rest.max.y = drawer.top() - COLUMN_GAP;
            let mut drawer_ui = child_ui(ui, drawer, "workshop_activity");
            activity_drawer(&mut drawer_ui, controller);
        }
        let rest = rest.with_max_y(rest.max.y.max(rest.min.y + 200.0));
        let left_width = (rest.width() * 0.25).clamp(LEFT_MIN_WIDTH, LEFT_WIDTH);
        let right_width = (rest.width() * 0.27).clamp(RIGHT_MIN_WIDTH, RIGHT_WIDTH);
        let left = Rect::from_min_size(rest.min, vec2(left_width, rest.height()));
        let right = Rect::from_min_max(pos2(rest.right() - right_width, rest.top()), rest.max);
        let center = Rect::from_min_max(
            pos2(left.right() + COLUMN_GAP, rest.top()),
            pos2(right.left() - COLUMN_GAP, rest.bottom()),
        );
        let mut left_ui = child_ui(ui, left, "workshop_left");
        self.left_column(&mut left_ui, controller, actions);
        let mut center_ui = child_ui(ui, center, "workshop_center");
        self.center_column(&mut center_ui, controller, actions);
        let mut right_ui = child_ui(ui, right, "workshop_right");
        self.right_column(&mut right_ui, controller, categories, actions);
    }

    /// The live status banner, with the Activity toggle beside it.
    fn status_row(
        &mut self,
        ui: &mut Ui,
        controller: &mut FurnitureWorkshopController,
        pipeline: &[PipelineStatus],
        actions: &mut Vec<WorkshopAction>,
    ) {
        let row = ui.available_rect_before_wrap();
        let toggles_width = 96.0;
        let banner_rect = Rect::from_min_max(
            row.min,
            pos2(row.right() - toggles_width - COLUMN_GAP, row.bottom()),
        );
        let mut banner_ui = child_ui(ui, banner_rect, "workshop_banner");
        banner(&mut banner_ui, controller, pipeline, actions);
        let height = banner_ui.min_rect().height();
        let toggles = Rect::from_min_size(
            pos2(row.right() - toggles_width, row.top()),
            vec2(toggles_width, height),
        );
        let count = controller.activity().len();
        let response = ui.put(
            toggles,
            egui::Button::new(format!("Activity ({count})")).selected(self.show_activity),
        );
        if response
            .on_hover_text("Everything the workshop did, newest first")
            .clicked()
        {
            self.show_activity = !self.show_activity;
        }
        ui.advance_cursor_after_rect(Rect::from_min_size(row.min, vec2(row.width(), height)));
    }
}

fn child_ui(ui: &mut Ui, rect: Rect, salt: &str) -> Ui {
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(salt)
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child
}

// -- status: stepper, banner, errors, activity -----------------------------

fn state_color(state: &StepState) -> Color32 {
    match state {
        StepState::Done => ink::success(),
        StepState::Running { .. } | StepState::ActionNeeded => ink::accent(),
        StepState::Failed => ink::error(),
        StepState::Stale => ink::warning(),
        StepState::Waiting | StepState::Skipped => ink::muted(),
    }
}

/// Paints the round status marker used by the stepper and checklists.
fn paint_state_icon(ui: &Ui, center: Pos2, radius: f32, state: &StepState, number: usize) {
    let painter = ui.painter();
    let white = Stroke::new(2.0, ink::on_status());
    let color = state_color(state);
    match state {
        StepState::Done => {
            painter.circle_filled(center, radius, color);
            painter.add(Shape::line(
                vec![
                    center + vec2(-radius * 0.45, 0.0),
                    center + vec2(-radius * 0.1, radius * 0.35),
                    center + vec2(radius * 0.5, -radius * 0.35),
                ],
                white,
            ));
        }
        StepState::Running { fraction } => {
            painter.circle_stroke(
                center,
                radius - 1.0,
                Stroke::new(2.5, color.gamma_multiply(0.25)),
            );
            let time = ui.input(|input| input.time) as f32;
            let (start, sweep) = match fraction {
                Some(fraction) => (
                    -std::f32::consts::FRAC_PI_2,
                    fraction.max(0.04) * std::f32::consts::TAU,
                ),
                None => (time * 4.0, 4.2),
            };
            let points = (0..=24)
                .map(|step| {
                    let angle = start + sweep * step as f32 / 24.0;
                    center + vec2(angle.cos(), angle.sin()) * (radius - 1.0)
                })
                .collect::<Vec<_>>();
            painter.add(Shape::line(points, Stroke::new(2.5, color)));
            if fraction.is_some() {
                let angle = time * 4.0;
                painter.circle_filled(
                    center + vec2(angle.cos(), angle.sin()) * (radius * 0.35),
                    1.8,
                    color,
                );
            }
        }
        StepState::Failed => {
            painter.circle_filled(center, radius, color);
            let d = radius * 0.38;
            painter.line_segment([center + vec2(-d, -d), center + vec2(d, d)], white);
            painter.line_segment([center + vec2(d, -d), center + vec2(-d, d)], white);
        }
        StepState::Stale => {
            painter.circle_filled(center, radius, color);
            painter.text(
                center,
                Align2::CENTER_CENTER,
                "!",
                FontId::proportional(radius * 1.4),
                ink::on_status(),
            );
        }
        StepState::ActionNeeded => {
            painter.circle_filled(center, radius, color);
            painter.text(
                center,
                Align2::CENTER_CENTER,
                number.to_string(),
                FontId::proportional(radius * 1.2),
                ink::on_accent(),
            );
        }
        StepState::Skipped => {
            painter.circle_stroke(center, radius - 1.0, Stroke::new(1.5, color));
            painter.line_segment(
                [
                    center - vec2(radius * 0.4, 0.0),
                    center + vec2(radius * 0.4, 0.0),
                ],
                Stroke::new(1.5, color),
            );
        }
        StepState::Waiting => {
            painter.circle_stroke(center, radius - 1.0, Stroke::new(1.5, color));
            painter.text(
                center,
                Align2::CENTER_CENTER,
                number.to_string(),
                FontId::proportional(radius * 1.2),
                color,
            );
        }
    }
}

fn state_word(state: &StepState) -> &'static str {
    match state {
        StepState::Waiting => "Waiting",
        StepState::ActionNeeded => "Your turn",
        StepState::Running { .. } => "Running",
        StepState::Done => "Done",
        StepState::Skipped => "Skipped",
        StepState::Stale => "Out of date",
        StepState::Failed => "Failed",
    }
}

/// The six pipeline steps side by side, each with a live status marker. The
/// details are in the tooltips.
fn stepper(ui: &mut Ui, pipeline: &[PipelineStatus]) {
    let height = 40.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(6),
        ink::card(),
        Stroke::new(1.0, ink::border()),
        StrokeKind::Inside,
    );
    let count = pipeline.len().max(1);
    let cell_width = rect.width() / count as f32;
    for (index, status) in pipeline.iter().enumerate() {
        let cell = Rect::from_min_size(
            rect.min + vec2(index as f32 * cell_width, 0.0),
            vec2(cell_width, height),
        );
        let current = matches!(
            status.state,
            StepState::Running { .. } | StepState::ActionNeeded
        );
        if current {
            ui.painter().rect_filled(
                cell.shrink2(vec2(6.0, 4.0)),
                CornerRadius::same(5),
                ink::card_selected(),
            );
        }
        let icon = pos2(cell.left() + 24.0, cell.center().y);
        paint_state_icon(ui, icon, 10.0, &status.state, index + 1);
        let title_color = match status.state {
            StepState::Waiting | StepState::Skipped => ink::muted(),
            StepState::Failed => ink::error(),
            _ => ink::title(),
        };
        let title_rect = Rect::from_min_max(
            pos2(icon.x + 18.0, cell.top()),
            pos2(cell.right() - 14.0, cell.bottom()),
        );
        let mut job = egui::text::LayoutJob::simple_singleline(
            status.step.title().to_owned(),
            FontId::proportional(13.0),
            title_color,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(title_rect.width().max(10.0));
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            pos2(title_rect.left(), cell.center().y - galley.size().y / 2.0),
            galley,
            title_color,
        );
        if index + 1 < count {
            let x = cell.right();
            let y = icon.y;
            ui.painter().add(Shape::line(
                vec![
                    pos2(x - 3.0, y - 5.0),
                    pos2(x + 2.0, y),
                    pos2(x - 3.0, y + 5.0),
                ],
                Stroke::new(1.5, ink::field_border()),
            ));
        }
        ui.interact(cell, Id::new(("workshop_step", index)), Sense::hover())
            .on_hover_text(format!(
                "{} · {}\n{}",
                status.step.title(),
                state_word(&status.state),
                status.detail
            ));
    }
}

/// One line that always says what is happening now, or what to do next.
fn banner(
    ui: &mut Ui,
    controller: &mut FurnitureWorkshopController,
    pipeline: &[PipelineStatus],
    actions: &mut Vec<WorkshopAction>,
) {
    let running = controller.job_kind().is_some()
        || controller.installation_state().is_some()
        || controller.is_exporting()
        || controller
            .server_state()
            .is_some_and(|state| state.is_busy());
    let attention = pipeline
        .iter()
        .find(|status| status.state == StepState::Failed)
        .or_else(|| {
            pipeline
                .iter()
                .find(|status| status.state == StepState::ActionNeeded)
        })
        .or_else(|| {
            pipeline
                .iter()
                .find(|status| status.state == StepState::Stale)
        });
    let (fill, edge) = if running {
        (ink::card_selected(), ink::accent())
    } else if let Some(status) = attention {
        match status.state {
            StepState::Failed => (ink::error_background(), ink::error()),
            StepState::Stale => (ink::warning_background(), ink::warning()),
            _ => (ink::card(), ink::accent()),
        }
    } else {
        (ink::success_background(), ink::success())
    };
    let frame = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, edge.gamma_multiply(0.5)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 8));
    frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.set_min_height(22.0);
        ui.horizontal(|ui| {
            if let Some(kind) = controller.job_kind() {
                ui.add(egui::Spinner::new().size(16.0).color(ink::accent()));
                let title = match kind {
                    JobKind::Cutouts => "Removing backgrounds".to_owned(),
                    JobKind::Generation => "Generating 3D model".to_owned(),
                };
                let progress = controller.progress().cloned().unwrap_or_default();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if themed_button(ui, "Cancel").clicked() {
                        actions.push(WorkshopAction::Cancel);
                    }
                    if let Some(elapsed) = controller.elapsed() {
                        ui.label(RichText::new(format_duration(elapsed)).monospace());
                    }
                    let bar = progress.fraction().map_or_else(
                        || egui::ProgressBar::new(0.0).animate(true),
                        |fraction| egui::ProgressBar::new(fraction).show_percentage(),
                    );
                    ui.add(bar.desired_width(160.0));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.label(RichText::new(title).strong())
                            .on_hover_text(controller.backend.label());
                        ui.add(
                            egui::Label::new(RichText::new(progress.message()).color(ink::muted()))
                                .truncate(),
                        );
                    });
                });
            } else if let Some(state) = controller.installation_state() {
                ui.add(egui::Spinner::new().size(16.0).color(ink::accent()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(progress) = controller.installation_progress() {
                        ui.add(
                            egui::ProgressBar::new(progress)
                                .show_percentage()
                                .desired_width(160.0),
                        );
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("Installing {}", controller.backend.label()))
                                .strong(),
                        );
                        ui.add(
                            egui::Label::new(RichText::new(state.message()).color(ink::muted()))
                                .truncate(),
                        );
                    });
                });
            } else if let Some((stage, elapsed)) = controller.export_progress() {
                ui.add(egui::Spinner::new().size(16.0).color(ink::accent()));
                ui.label(RichText::new("Adding to furniture").strong());
                ui.label(RichText::new(stage.label()).color(ink::muted()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format_duration(elapsed)).monospace());
                });
            } else if running {
                ui.add(egui::Spinner::new().size(16.0).color(ink::accent()));
                ui.label(RichText::new("Starting the model server").strong());
                if let Some(message) = controller.server_status_message() {
                    ui.add(egui::Label::new(RichText::new(message).color(ink::muted())).truncate());
                }
            } else if let Some(status) = attention {
                let prefix = match status.state {
                    StepState::Failed => "Problem",
                    StepState::Stale => "Out of date",
                    _ => "Next",
                };
                ui.label(RichText::new(prefix).strong().color(edge));
                ui.add(egui::Label::new(&status.detail).truncate())
                    .on_hover_text(format!("{} · {}", status.step.title(), status.detail));
            } else {
                let detail = pipeline
                    .iter()
                    .find(|status| status.step == PipelineStep::Catalog)
                    .map(|status| status.detail.clone())
                    .unwrap_or_default();
                let library = controller.exported().map(|record| record.library.clone());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(library) = library
                        && themed_button(ui, "Show in folder")
                            .on_hover_text(library.display().to_string())
                            .clicked()
                    {
                        actions.push(WorkshopAction::ShowInFolder(library));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.label(RichText::new("✔ All done").strong().color(ink::success()));
                        ui.add(egui::Label::new(detail).truncate());
                    });
                });
            }
        });
    });
}

/// Returns true when the user dismissed the error.
fn error_strip(ui: &mut Ui, error: &str) -> bool {
    let mut dismissed = false;
    egui::Frame::new()
        .fill(ink::error_background())
        .stroke(Stroke::new(1.0, ink::error().gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("✖").color(ink::error()));
                let width = (ui.available_width() - 90.0).max(100.0);
                ui.add_sized(
                    [width, 0.0],
                    egui::Label::new(RichText::new(error).color(ink::error())).wrap(),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    dismissed = themed_button(ui, "Dismiss").clicked();
                });
            });
        });
    dismissed
}

fn time_ago(at: Instant) -> String {
    let seconds = at.elapsed().as_secs();
    match seconds {
        0..=4 => "just now".to_owned(),
        5..=59 => format!("{seconds} s ago"),
        60..=3599 => format!("{} min ago", seconds / 60),
        _ => format!("{} h ago", seconds / 3600),
    }
}

fn activity_drawer(ui: &mut Ui, controller: &FurnitureWorkshopController) {
    egui::Frame::new()
        .fill(ink::card())
        .stroke(Stroke::new(1.0, ink::border()))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.label(RichText::new("Activity").strong());
            egui::ScrollArea::vertical()
                .id_salt("workshop_activity_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if controller.activity().is_empty() {
                        ui.label(RichText::new("Nothing has happened yet.").color(ink::muted()));
                    }
                    for entry in controller.activity().iter().rev() {
                        ui.horizontal(|ui| {
                            let (symbol, color) = match entry.kind {
                                ActivityKind::Info => ("•", ink::muted()),
                                ActivityKind::Success => ("✔", ink::success()),
                                ActivityKind::Warning => ("⚠", ink::warning()),
                                ActivityKind::Error => ("✖", ink::error()),
                            };
                            ui.add_sized(
                                [70.0, 16.0],
                                egui::Label::new(
                                    RichText::new(time_ago(entry.at))
                                        .small()
                                        .color(ink::muted()),
                                ),
                            );
                            ui.label(RichText::new(symbol).color(color));
                            ui.add(egui::Label::new(&entry.message).wrap());
                        });
                    }
                });
        });
}

// -- left column: AI model, settings, generate -----------------------------

/// A titled white card.
fn card<R>(ui: &mut Ui, title: &str, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let inner = egui::Frame::new()
        .fill(ink::card())
        .stroke(Stroke::new(1.0, ink::border()))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(title).strong().size(13.0).color(ink::title()));
            ui.add_space(4.0);
            add_contents(ui)
        })
        .inner;
    ui.add_space(8.0);
    inner
}

fn hint(ui: &mut Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(RichText::new(text.into()).small().color(ink::muted())).wrap());
}

/// A compact selectable option with a round marker and a title; the
/// explanation is in the tooltip.
fn option_card(
    ui: &mut Ui,
    id: Id,
    selected: bool,
    enabled: bool,
    title: &str,
    tooltip: &str,
    badge: Option<(&str, Color32)>,
) -> egui::Response {
    let frame = egui::Frame::new()
        .fill(if selected {
            ink::card_selected()
        } else {
            ink::card()
        })
        .stroke(Stroke::new(
            if selected { 1.5 } else { 1.0 },
            if selected {
                ink::accent()
            } else {
                ink::field_border()
            },
        ))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 8));
    let shown = frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            let (marker, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            let center = marker.center();
            ui.painter().circle_stroke(
                center,
                6.5,
                Stroke::new(
                    1.5,
                    if selected {
                        ink::accent()
                    } else {
                        ink::field_border()
                    },
                ),
            );
            if selected {
                ui.painter().circle_filled(center, 3.5, ink::accent());
            }
            // The badge is laid out first so a long title is elided instead
            // of running underneath it.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some((badge, color)) = badge {
                    ui.label(RichText::new(badge).small().color(color));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(title).strong().color(ink::title()))
                            .truncate(),
                    );
                });
            });
        });
    });
    ui.add_space(4.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui
        .interact(shown.response.rect, id, sense)
        .on_hover_text(tooltip);
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

impl WorkshopWindow {
    fn left_column(
        &mut self,
        ui: &mut Ui,
        controller: &mut FurnitureWorkshopController,
        actions: &mut Vec<WorkshopAction>,
    ) {
        pinned_footer_column(
            ui,
            "workshop_left",
            &mut self.left_footer,
            &mut (controller, actions),
            |ui, (controller, actions)| {
                card(ui, "AI model", |ui| model_section(ui, controller, actions));
                card(ui, "Settings", |ui| settings_section(ui, controller));
            },
            |ui, (controller, actions)| generate_card(ui, controller, actions),
        );
    }
}

/// Splits a column into a scrolling body and a footer pinned to its bottom.
/// The footer is placed at the height it measured in the previous frame, so
/// the two never overlap whatever the footer shows.
fn pinned_footer_column<S>(
    ui: &mut Ui,
    salt: &str,
    footer_height: &mut f32,
    state: &mut S,
    body: impl FnOnce(&mut Ui, &mut S),
    footer: impl FnOnce(&mut Ui, &mut S),
) {
    let rect = ui.max_rect();
    let height = footer_height.clamp(0.0, rect.height() * 0.7);
    let footer_rect = Rect::from_min_max(pos2(rect.left(), rect.bottom() - height), rect.max);
    let top = Rect::from_min_max(
        rect.min,
        pos2(
            rect.right(),
            (footer_rect.top() - COLUMN_GAP).max(rect.top()),
        ),
    );
    let mut top_ui = child_ui(ui, top, &format!("{salt}_body"));
    egui::ScrollArea::vertical()
        .id_salt(format!("{salt}_scroll"))
        .auto_shrink([false, false])
        .show(&mut top_ui, |ui| body(ui, state));
    let mut footer_ui = child_ui(ui, footer_rect, &format!("{salt}_footer"));
    footer(&mut footer_ui, state);
    let measured = footer_ui.min_rect().height();
    if (measured - *footer_height).abs() > 0.5 {
        *footer_height = measured;
        ui.ctx().request_repaint();
    }
    ui.advance_cursor_after_rect(rect);
}

fn model_section(
    ui: &mut Ui,
    controller: &mut FurnitureWorkshopController,
    actions: &mut Vec<WorkshopAction>,
) {
    let busy = controller.job_kind().is_some()
        || controller.installation_state().is_some()
        || controller.is_exporting();
    let mut choices = vec![
        (
            BackendKind::NativeTrellis2,
            "Best with one clear photo, ideally a three-quarter view.\nRealistic PBR materials.",
        ),
        (
            BackendKind::NativeHunyuan3d,
            "Best with 2–5 photos: front, sides and back shape the model;\nevery photo guides the paint.",
        ),
    ];
    if !controller.backend.is_native() {
        choices.push((controller.backend, "Runs as a separate local model server."));
    }
    for (backend, tagline) in choices {
        let selected = controller.backend == backend;
        let badge = selected.then(|| {
            if controller.models_installed() {
                ("✔ Ready", ink::success())
            } else {
                ("Not installed", ink::warning())
            }
        });
        let tooltip = format!("{tagline}\n\n{}", backend.license_note());
        let response = option_card(
            ui,
            Id::new(("workshop_backend", backend.label())),
            selected,
            !busy,
            backend.label(),
            &tooltip,
            badge,
        );
        if response.clicked() && !selected {
            controller.set_backend(backend);
        }
    }

    if controller.backend.is_native() {
        if let Some(state) = controller.installation_state() {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.add(egui::Label::new(state.message()).truncate());
            });
            if let Some(progress) = controller.installation_progress() {
                ui.add(egui::ProgressBar::new(progress).show_percentage());
            }
        } else if !controller.models_installed() {
            ui.add_space(2.0);
            ui.add_enabled_ui(!busy, |ui| {
                if themed_primary_button(ui, ui.available_width(), "Install AI model…")
                    .on_hover_text(
                        "Downloads several gigabytes once, then runs on this computer's GPU",
                    )
                    .clicked()
                {
                    actions.push(WorkshopAction::InstallModels);
                }
            });
        }
    } else {
        server_controls(ui, controller, actions);
    }
}

fn server_controls(
    ui: &mut Ui,
    controller: &FurnitureWorkshopController,
    actions: &mut Vec<WorkshopAction>,
) {
    let state = controller.server_state();
    let busy = state.as_ref().is_some_and(|state| state.is_busy());
    let ready = state.as_ref().is_some_and(|state| state.is_ready());
    let installing = controller.installation_state().is_some();
    ui.horizontal(|ui| {
        if (ready || busy) && controller.server_is_managed() {
            if themed_button(ui, "Stop server").clicked() {
                actions.push(WorkshopAction::StopServer);
            }
        } else {
            ui.add_enabled_ui(!installing && !busy, |ui| {
                if themed_button(ui, "Start server")
                    .on_hover_text("Load the local model and start its inference server")
                    .clicked()
                {
                    actions.push(WorkshopAction::StartServer);
                }
            });
        }
        if busy || installing {
            ui.spinner();
        }
    });
    if let Some(state) = &state {
        let color = if state.is_ready() {
            ink::success()
        } else if state.is_busy() {
            ink::muted()
        } else {
            ink::error()
        };
        let message = controller
            .server_status_message()
            .unwrap_or_else(|| state.message());
        ui.add(egui::Label::new(RichText::new(&message).small().color(color)).truncate())
            .on_hover_text(&message);
        let log = controller.server_log();
        if !log.is_empty() {
            egui::CollapsingHeader::new("Server output")
                .id_salt("workshop_server_log")
                .default_open(busy)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("workshop_server_log_scroll")
                        .max_height(120.0)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in log.iter().rev().take(60).rev() {
                                ui.label(RichText::new(line).small().monospace());
                            }
                        });
                });
        }
    } else if let Some(state) = controller.installation_state() {
        ui.label(RichText::new(state.message()).small().color(ink::muted()));
    }
}

fn settings_section(ui: &mut Ui, controller: &mut FurnitureWorkshopController) {
    let idle = controller.job_kind().is_none();
    ui.add_enabled_ui(idle, |ui| {
        ui.label(RichText::new("Detail level").color(ink::muted()));
        let options = furniture_workshop::quality_options();
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0;
            for (quality, tip) in options {
                let label = quality.label();
                let needed = ui
                    .painter()
                    .layout_no_wrap(
                        label.to_owned(),
                        egui::TextStyle::Button.resolve(ui.style()),
                        Color32::WHITE,
                    )
                    .size()
                    .x
                    + 2.0 * ui.spacing().button_padding.x;
                let label = if width < needed {
                    label.split(' ').next().unwrap_or(label)
                } else {
                    label
                };
                let button = egui::Button::selectable(controller.request.quality == quality, label)
                    .truncate();
                if ui
                    .add_sized(vec2(width, dialog_theme::BUTTON_HEIGHT), button)
                    .on_hover_text(tip)
                    .clicked()
                {
                    controller.request.quality = quality;
                }
            }
        });
        ui.add_space(6.0);

        themed_checkbox(
            ui,
            &mut controller.request.remove_background,
            "Remove background",
        )
        .on_hover_text(
            "Recommended. You check the cutouts before the long 3D step.\nTurn it off for tight \
             product shots on plain white, where pale parts could be erased.",
        );
        themed_checkbox(ui, &mut controller.use_measurements, "I know the real size")
            .on_hover_text(
                "The finished model is scaled to these measurements.\nOtherwise the size is \
                 estimated; you can change it afterwards.",
            );
        if controller.use_measurements && controller.asset().is_none() {
            ui.indent("workshop_measurements_indent", |ui| {
                egui::Grid::new("workshop_measurements")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        let dimensions = &mut controller.dimensions;
                        for (label, value) in [
                            ("Width", &mut dimensions.width),
                            ("Depth", &mut dimensions.depth),
                            ("Height", &mut dimensions.height),
                        ] {
                            ui.label(label);
                            ui.add(
                                egui::DragValue::new(value)
                                    .range(0.1..=10_000.0)
                                    .speed(0.5)
                                    .suffix(" cm"),
                            );
                            ui.end_row();
                        }
                    });
            });
        }
        ui.add_space(4.0);

        egui::CollapsingHeader::new("Advanced")
            .id_salt("workshop_advanced")
            .default_open(false)
            .show(ui, |ui| advanced_settings(ui, controller));
    });
}

fn advanced_settings(ui: &mut Ui, controller: &mut FurnitureWorkshopController) {
    let request = &mut controller.request;
    egui::Grid::new("workshop_advanced_grid")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label("Shape steps")
                .on_hover_text("More steps refine the geometry but take longer");
            ui.add(egui::DragValue::new(&mut request.geometry_steps).range(1..=50));
            ui.end_row();

            ui.label("Material steps")
                .on_hover_text("More steps refine the texture but take longer");
            ui.add(egui::DragValue::new(&mut request.texture_steps).range(1..=50));
            ui.end_row();

            ui.label("Guidance")
                .on_hover_text("How closely the model follows the photos");
            ui.add(
                egui::DragValue::new(&mut request.guidance)
                    .speed(0.1)
                    .range(0.1..=20.0),
            );
            ui.end_row();

            ui.label("Texture size");
            egui::ComboBox::from_id_salt("workshop_texture_size")
                .selected_text(format!("{} px", request.texture_size))
                .show_ui(ui, |ui| {
                    for size in [512_u32, 1024, 2048, 4096] {
                        ui.selectable_value(&mut request.texture_size, size, format!("{size} px"));
                    }
                });
            ui.end_row();

            ui.label("Triangle target").on_hover_text(
                "Approximate target. The textured mesh may be larger to keep surface detail.",
            );
            ui.add(
                egui::DragValue::new(&mut request.face_budget)
                    .speed(1000.0)
                    .range(1_000..=1_000_000),
            );
            ui.end_row();

            let mut fixed_seed = request.seed.is_some();
            if ui
                .checkbox(&mut fixed_seed, "Fixed seed")
                .on_hover_text("Reuse a seed to reproduce the same result")
                .changed()
            {
                request.seed = fixed_seed.then_some(1234);
            }
            if let Some(seed) = request.seed.as_mut() {
                ui.add(egui::DragValue::new(seed).range(0..=u64::from(u32::MAX)));
            }
            ui.end_row();
        });
    if themed_button(ui, "Restore recommended settings").clicked() {
        controller.apply_backend_defaults();
    }
}

/// A white card without a title, used for the pinned column footers.
fn footer_card<R>(ui: &mut Ui, accent: bool, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(if accent {
            ink::card_selected()
        } else {
            ink::card()
        })
        .stroke(Stroke::new(
            1.0,
            if accent {
                ink::accent().gamma_multiply(0.6)
            } else {
                ink::border()
            },
        ))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui)
        })
        .inner
}

fn generate_card(
    ui: &mut Ui,
    controller: &mut FurnitureWorkshopController,
    actions: &mut Vec<WorkshopAction>,
) {
    let ready = controller.job_kind().is_none() && controller.generation_blocker().is_none();
    footer_card(ui, ready && controller.asset().is_none(), |ui| {
        if controller.job_kind().is_some() {
            let progress = controller.progress().cloned().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if themed_button(ui, "Cancel").clicked() {
                        actions.push(WorkshopAction::Cancel);
                    }
                    let bar = progress.fraction().map_or_else(
                        || egui::ProgressBar::new(0.0).animate(true),
                        |fraction| egui::ProgressBar::new(fraction).show_percentage(),
                    );
                    ui.add(bar.desired_width(ui.available_width()))
                        .on_hover_text(progress.message());
                });
            });
            return;
        }
        let blocker = controller.generation_blocker();
        let reviewed =
            controller.request.remove_background && controller.prepared_photos().is_some();
        let (label, tip) = if controller.needs_photo_preparation() {
            (
                "Prepare cutouts",
                "Step 1 of 2: removes the backgrounds so you can check them\nbefore the long 3D generation.",
            )
        } else if controller.asset().is_some() {
            (
                "Generate again",
                "Replaces the current model with a new one.",
            )
        } else if reviewed {
            (
                "Generate 3D model",
                "Step 2 of 2: takes a few minutes on the GPU.\nYou can keep designing meanwhile.",
            )
        } else {
            (
                "Generate 3D model",
                "Takes a few minutes on the GPU.\nYou can keep designing meanwhile.",
            )
        };
        let tip = blocker.clone().unwrap_or_else(|| tip.to_owned());
        ui.add_enabled_ui(blocker.is_none(), |ui| {
            if themed_primary_button(ui, ui.available_width(), label)
                .on_hover_text(&tip)
                .on_disabled_hover_text(&tip)
                .clicked()
            {
                actions.push(WorkshopAction::Generate);
            }
        });
    });
}
// -- center column: photos -------------------------------------------------

/// A toolbar request applied once the canvas size is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewCommand {
    ZoomIn,
    ZoomOut,
    Fit,
    ActualSize,
}

/// What the canvas can show for the current photo.
enum CanvasImage {
    Ready {
        texture: egui::TextureId,
        size: Vec2,
    },
    Loading,
    Failed(String),
}

fn canvas_image(cache: &mut ImageCache, ctx: &egui::Context, photo: &SourceImage) -> CanvasImage {
    match cache.get(ctx, photo) {
        CachedImage::Ready { full, size, .. } => CanvasImage::Ready {
            texture: full.id(),
            size: vec2(size[0] as f32, size[1] as f32),
        },
        CachedImage::Loading => CanvasImage::Loading,
        CachedImage::Failed(message) => CanvasImage::Failed(message.clone()),
    }
}

fn displayed_photo(
    controller: &FurnitureWorkshopController,
    index: usize,
    cutout: bool,
) -> &SourceImage {
    if cutout
        && let Some(prepared) = controller
            .prepared_photos()
            .and_then(|photos| photos.get(index))
    {
        return prepared;
    }
    &controller.photos()[index]
}

fn is_image_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            IMAGE_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
        })
}

fn tab_button(ui: &mut Ui, selected: bool, text: String) -> bool {
    let color = if selected {
        ink::accent()
    } else {
        ink::label()
    };
    let response = ui.add(
        egui::Button::new(RichText::new(text).size(13.0).strong().color(color))
            .frame(false)
            .min_size(vec2(96.0, 30.0)),
    );
    if selected || response.hovered() {
        let rect = response.rect;
        ui.painter().line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(
                if selected { 2.5 } else { 1.5 },
                if selected {
                    ink::accent()
                } else {
                    ink::field_border()
                },
            ),
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

impl WorkshopWindow {
    fn center_column(
        &mut self,
        ui: &mut Ui,
        controller: &mut FurnitureWorkshopController,
        actions: &mut Vec<WorkshopAction>,
    ) {
        let can_add = controller.photos().len() < MAX_PHOTOS && controller.job_kind().is_none();
        let dropped = ui.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .filter(|path| is_image_path(path))
                .collect::<Vec<_>>()
        });
        if !dropped.is_empty() && can_add {
            self.tab = CenterTab::Photos;
            actions.push(WorkshopAction::AddPhotoPaths(dropped));
        }
        let hovering_files = ui.input(|input| !input.raw.hovered_files.is_empty());

        let tabs = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let photos = controller.photos().len();
            if tab_button(
                ui,
                self.tab == CenterTab::Photos,
                format!("Photos {photos}/{MAX_PHOTOS}"),
            ) {
                self.tab = CenterTab::Photos;
            }
            let model_label = if controller.job_kind() == Some(JobKind::Generation) {
                "3D model …".to_owned()
            } else if controller.asset().is_some() {
                "3D model ✔".to_owned()
            } else {
                "3D model".to_owned()
            };
            if tab_button(ui, self.tab == CenterTab::Model, model_label) {
                self.tab = CenterTab::Model;
            }
            if tab_button(ui, self.tab == CenterTab::Info, "Info".to_owned()) {
                self.tab = CenterTab::Info;
            }
        });
        let line_y = tabs.response.rect.bottom();
        ui.painter().line_segment(
            [
                pos2(ui.max_rect().left(), line_y),
                pos2(ui.max_rect().right(), line_y),
            ],
            Stroke::new(1.0, ink::border()),
        );
        ui.add_space(8.0);
        let area = ui.available_rect_before_wrap();
        match self.tab {
            CenterTab::Photos => self.photos_tab(ui, controller, can_add, actions),
            CenterTab::Model => self.model_tab(ui, controller),
            CenterTab::Info => info_tab(ui, controller),
        }
        if hovering_files {
            let painter = ui.painter_at(area);
            painter.rect_filled(
                area,
                CornerRadius::same(8),
                ink::accent().gamma_multiply(0.18),
            );
            painter.rect_stroke(
                area.shrink(2.0),
                CornerRadius::same(8),
                Stroke::new(2.0, ink::accent()),
                StrokeKind::Inside,
            );
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                if can_add {
                    "Drop to add the photos"
                } else {
                    "No more photos can be added right now"
                },
                FontId::proportional(20.0),
                ink::accent(),
            );
        }
    }

    fn photos_tab(
        &mut self,
        ui: &mut Ui,
        controller: &mut FurnitureWorkshopController,
        can_add: bool,
        actions: &mut Vec<WorkshopAction>,
    ) {
        if controller.photos().is_empty() {
            empty_photos(ui, can_add, actions);
            return;
        }
        let idle = controller.job_kind().is_none();
        let has_cutouts = controller.prepared_photos().is_some();
        let showing_cutout = self.layer == Layer::Cutout && has_cutouts;
        let editable = !showing_cutout && idle;
        let index = self.selected;
        let crop = controller.photos()[index].crop;
        let mut clear_crop = false;
        let show_role = controller.backend == BackendKind::NativeHunyuan3d;
        // The view-role picker drops to its own row when the toolbar would
        // otherwise run out of room.
        let role_inline = show_role && ui.available_width() >= 470.0;

        ui.horizontal(|ui| {
            ui.add_enabled_ui(editable, |ui| {
                for (tool, label, tip) in [
                    (
                        Tool::Crop,
                        "Crop",
                        "Drag a box around the furniture to leave out labels, arrows and other objects.\nRight-drag or Space+drag pans.",
                    ),
                    (Tool::Pan, "Pan", "Drag to move around a zoomed photo"),
                ] {
                    if ui
                        .add(egui::Button::selectable(self.tool == tool, label))
                        .on_hover_text(tip)
                        .on_disabled_hover_text(if idle {
                            "Switch to Original to edit the crop"
                        } else {
                            "Photos can't be changed while the model is working"
                        })
                        .clicked()
                    {
                        self.tool = tool;
                    }
                }
                clear_crop = ui
                    .add_enabled(crop.is_some(), egui::Button::new("Reset crop"))
                    .on_hover_text("Use the whole photo")
                    .clicked();
            });
            if has_cutouts {
                ui.separator();
                for (layer, label, tip) in [
                    (Layer::Original, "Original", "The photo as you added it"),
                    (
                        Layer::Cutout,
                        "Cutout",
                        "What the AI model will see. Check that every part survived;\nif not, adjust the crop or turn off background removal.",
                    ),
                ] {
                    if ui
                        .add(egui::Button::selectable(self.layer == layer, label))
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.layer = layer;
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("Enlarge")
                    .on_hover_text("Open this photo in its own large, resizable window")
                    .clicked()
                {
                    self.viewer_open = true;
                }
                if role_inline {
                    view_role_combo(ui, controller, index, idle);
                }
            });
        });
        if show_role && !role_inline {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("View").color(ink::muted()));
                view_role_combo(ui, controller, index, idle);
            });
        }
        if clear_crop {
            controller.set_crop(index, None);
        }
        ui.add_space(6.0);

        let area = ui.available_rect_before_wrap();
        let filmstrip_height = 112.0;
        let canvas_rect = Rect::from_min_max(
            area.min,
            pos2(
                area.right(),
                (area.bottom() - filmstrip_height - 8.0).max(area.top() + 120.0),
            ),
        );
        let photo = displayed_photo(controller, index, showing_cutout);
        let image = canvas_image(&mut self.cache, ui.ctx(), photo);
        let new_crop = photo_canvas(
            ui,
            canvas_rect,
            Id::new("workshop_photo_canvas"),
            &mut self.canvas,
            CanvasSetup {
                tool: self.tool,
                photo: index,
                cutout: showing_cutout,
                crop: if showing_cutout { None } else { crop },
                editable,
            },
            image,
        );
        if let Some(new_crop) = new_crop {
            controller.set_crop(index, new_crop);
        }
        if let Some(command) = zoom_overlay(
            ui,
            canvas_rect,
            "workshop_canvas_zoom",
            self.canvas.last_scale,
        ) {
            self.canvas.pending = Some(command);
            ui.ctx().request_repaint();
        }
        ui.advance_cursor_after_rect(canvas_rect);

        let strip = Rect::from_min_max(pos2(area.left(), canvas_rect.bottom() + 8.0), area.max);
        let mut strip_ui = child_ui(ui, strip, "workshop_filmstrip");
        self.filmstrip(&mut strip_ui, controller, can_add, idle, actions);
        ui.advance_cursor_after_rect(strip);
    }

    fn filmstrip(
        &mut self,
        ui: &mut Ui,
        controller: &mut FurnitureWorkshopController,
        can_add: bool,
        idle: bool,
        actions: &mut Vec<WorkshopAction>,
    ) {
        let tile = vec2(112.0, 104.0);
        let mut remove = None;
        egui::ScrollArea::horizontal()
            .id_salt("workshop_filmstrip_scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let multiview = controller.backend == BackendKind::NativeHunyuan3d;
                    for index in 0..controller.photos().len() {
                        let photo = &controller.photos()[index];
                        let (rect, response) = ui.allocate_exact_size(tile, Sense::click());
                        let selected = index == self.selected;
                        let painter = ui.painter_at(rect);
                        painter.rect(
                            rect,
                            CornerRadius::same(6),
                            if selected {
                                ink::card_selected()
                            } else {
                                ink::card()
                            },
                            Stroke::new(
                                if selected { 2.0 } else { 1.0 },
                                if selected {
                                    ink::accent()
                                } else if response.hovered() {
                                    ink::accent().gamma_multiply(0.6)
                                } else {
                                    ink::field_border()
                                },
                            ),
                            StrokeKind::Inside,
                        );
                        let image_area = Rect::from_min_max(
                            rect.min + vec2(5.0, 5.0),
                            pos2(rect.right() - 5.0, rect.bottom() - 20.0),
                        );
                        match self.cache.get(ui.ctx(), photo) {
                            CachedImage::Ready { thumbnail, .. } => {
                                let size = thumbnail.size_vec2();
                                let scale =
                                    (image_area.width() / size.x).min(image_area.height() / size.y);
                                let shown =
                                    Rect::from_center_size(image_area.center(), size * scale);
                                painter.image(
                                    thumbnail.id(),
                                    shown,
                                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                                if let Some([left, top, right, bottom]) = photo.crop {
                                    let crop = Rect::from_min_max(
                                        shown.min + shown.size() * vec2(left, top),
                                        shown.min + shown.size() * vec2(right, bottom),
                                    );
                                    painter.rect_stroke(
                                        crop,
                                        CornerRadius::ZERO,
                                        Stroke::new(1.5, ink::crop()),
                                        StrokeKind::Outside,
                                    );
                                }
                            }
                            CachedImage::Loading => {
                                egui::Spinner::new().size(18.0).paint_at(
                                    ui,
                                    Rect::from_center_size(image_area.center(), Vec2::splat(18.0)),
                                );
                            }
                            CachedImage::Failed(_) => {
                                painter.text(
                                    image_area.center(),
                                    Align2::CENTER_CENTER,
                                    "Unreadable",
                                    FontId::proportional(11.0),
                                    ink::error(),
                                );
                            }
                        }
                        let caption = if multiview {
                            photo.view.label().to_owned()
                        } else if index == 0 {
                            "Main".to_owned()
                        } else {
                            "Unused".to_owned()
                        };
                        let caption_color = if !multiview && index > 0 {
                            ink::warning()
                        } else {
                            ink::label()
                        };
                        let mut job = egui::text::LayoutJob::simple_singleline(
                            format!("{}  {caption}", index + 1),
                            FontId::proportional(10.5),
                            caption_color,
                        );
                        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 12.0);
                        let galley = painter.layout_job(job);
                        painter.galley(
                            pos2(
                                rect.left() + 6.0,
                                rect.bottom() - 10.0 - galley.size().y / 2.0,
                            ),
                            galley,
                            caption_color,
                        );
                        if photo.crop.is_some() {
                            badge(
                                &painter,
                                pos2(rect.left() + 8.0, rect.top() + 8.0),
                                "Cropped",
                            );
                        }
                        let usage = if multiview {
                            ""
                        } else if index == 0 {
                            "\nTRELLIS.2 builds the model from this photo"
                        } else {
                            "\nTRELLIS.2 only uses the first photo"
                        };
                        let response = response.on_hover_text(format!("{}{usage}", photo.name));
                        if response.clicked() {
                            self.selected = index;
                        }
                        if idle && (response.hovered() || selected) {
                            let close = Rect::from_center_size(
                                pos2(rect.right() - 12.0, rect.top() + 12.0),
                                Vec2::splat(18.0),
                            );
                            let close_response = ui
                                .interact(
                                    close,
                                    Id::new(("workshop_remove_photo", index)),
                                    Sense::click(),
                                )
                                .on_hover_text("Remove this photo");
                            painter.circle_filled(
                                close.center(),
                                9.0,
                                if close_response.hovered() {
                                    dialog_theme::palette().close_hovered
                                } else {
                                    Color32::from_black_alpha(150)
                                },
                            );
                            let d = 3.5;
                            let stroke = Stroke::new(1.5, Color32::WHITE);
                            painter.line_segment(
                                [close.center() + vec2(-d, -d), close.center() + vec2(d, d)],
                                stroke,
                            );
                            painter.line_segment(
                                [close.center() + vec2(d, -d), close.center() + vec2(-d, d)],
                                stroke,
                            );
                            if close_response.clicked() {
                                remove = Some(index);
                            }
                        }
                    }
                    if controller.photos().len() < MAX_PHOTOS {
                        let (rect, response) = ui.allocate_exact_size(tile, Sense::click());
                        let hovered = response.hovered() && can_add;
                        let color = if !can_add {
                            ink::disabled()
                        } else if hovered {
                            ink::accent()
                        } else {
                            ink::muted()
                        };
                        dashed_rect(ui, rect.shrink(1.0), color);
                        ui.painter().text(
                            rect.center() - vec2(0.0, 10.0),
                            Align2::CENTER_CENTER,
                            "+",
                            FontId::proportional(26.0),
                            color,
                        );
                        ui.painter().text(
                            rect.center() + vec2(0.0, 18.0),
                            Align2::CENTER_CENTER,
                            "Add photo",
                            FontId::proportional(11.5),
                            color,
                        );
                        if can_add
                            && response
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(
                                    "Choose photos, or drop them anywhere on this window",
                                )
                                .clicked()
                        {
                            actions.push(WorkshopAction::PickPhotos(ui.ctx().viewport_id()));
                        }
                    }
                });
            });
        if let Some(index) = remove {
            controller.remove_photo(index);
            if self.selected > index || self.selected >= controller.photos().len() {
                self.selected = self.selected.saturating_sub(1);
            }
            self.canvas.showing = None;
        }
    }
}

fn badge(painter: &egui::Painter, at: Pos2, text: &str) {
    let galley =
        painter.layout_no_wrap(text.to_owned(), FontId::proportional(10.0), ink::on_crop());
    let rect = Rect::from_min_size(at - vec2(3.0, 2.0), galley.size() + vec2(8.0, 4.0));
    painter.rect_filled(rect, CornerRadius::same(3), ink::crop().gamma_multiply(0.9));
    painter.galley(rect.min + vec2(4.0, 2.0), galley, ink::on_crop());
}

fn dashed_rect(ui: &Ui, rect: Rect, color: Color32) {
    let points = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    ui.painter().extend(Shape::dashed_line(
        &points,
        Stroke::new(1.5, color),
        6.0,
        4.0,
    ));
}

fn view_role_combo(
    ui: &mut Ui,
    controller: &mut FurnitureWorkshopController,
    index: usize,
    idle: bool,
) {
    ui.add_enabled_ui(idle, |ui| {
        let role = &mut controller.request.images[index].view;
        egui::ComboBox::from_id_salt("workshop_view_role")
            .selected_text(role.label())
            .width(120.0)
            .show_ui(ui, |ui| {
                for choice in ViewRole::ALL {
                    ui.selectable_value(role, choice, choice.label());
                }
            })
            .response
            .on_hover_text(
                "Which side of the piece this photo shows.\nFront, side and back views shape the model; appearance references only guide the paint.",
            );
    });
}

fn empty_photos(ui: &mut Ui, can_add: bool, actions: &mut Vec<WorkshopAction>) {
    let rect = ui.available_rect_before_wrap();
    let response = ui
        .interact(rect, Id::new("workshop_empty_photos"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        CornerRadius::same(8),
        if response.hovered() {
            ink::card_selected()
        } else {
            ink::card()
        },
    );
    dashed_rect(
        ui,
        rect.shrink(2.0),
        if response.hovered() {
            ink::accent()
        } else {
            ink::field_border()
        },
    );
    let center = rect.center();
    painter.text(
        center - vec2(0.0, 44.0),
        Align2::CENTER_CENTER,
        "+",
        FontId::proportional(48.0),
        ink::accent(),
    );
    painter.text(
        center + vec2(0.0, 4.0),
        Align2::CENTER_CENTER,
        "Drop photos of your furniture here",
        FontId::proportional(20.0),
        ink::title(),
    );
    painter.text(
        center + vec2(0.0, 32.0),
        Align2::CENTER_CENTER,
        "or click to browse · up to 5 photos",
        FontId::proportional(13.0),
        ink::muted(),
    );
    let response = response.on_hover_text(
        "PNG, JPEG, WebP, AVIF, GIF or BMP.\nShow the whole piece on a plain background; see Info for more tips.",
    );
    if response.clicked() && can_add {
        actions.push(WorkshopAction::PickPhotos(ui.ctx().viewport_id()));
    }
    ui.advance_cursor_after_rect(rect);
}

/// How a canvas should present the current photo.
struct CanvasSetup {
    tool: Tool,
    photo: usize,
    cutout: bool,
    crop: Option<[f32; 4]>,
    editable: bool,
}

/// Draws a zoomable, pannable photo with an editable crop. Returns the new
/// crop when the user changed it.
fn photo_canvas(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    state: &mut PhotoCanvas,
    setup: CanvasSetup,
    image: CanvasImage,
) -> Option<Option<[f32; 4]>> {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(8), ink::canvas());
    let (texture, size) = match image {
        CanvasImage::Ready { texture, size } => (texture, size),
        CanvasImage::Loading => {
            egui::Spinner::new()
                .size(32.0)
                .color(ink::canvas_text())
                .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(32.0)));
            painter.text(
                rect.center() + vec2(0.0, 34.0),
                Align2::CENTER_CENTER,
                "Loading photo…",
                FontId::proportional(13.0),
                ink::canvas_text(),
            );
            return None;
        }
        CanvasImage::Failed(message) => {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                format!("This photo can't be shown: {message}"),
                FontId::proportional(13.0),
                Color32::from_rgb(0xff, 0x8a, 0x80),
            );
            return None;
        }
    };
    let key = (setup.photo, setup.cutout);
    if state.showing != Some(key) {
        state.view = ImageView::default();
        state.crop_drag = None;
        state.showing = Some(key);
    }
    let fit = ImageView::fit_scale(rect.size(), size);
    match state.pending.take() {
        Some(ViewCommand::ZoomIn) => state.view.zoom_by(1.25, Vec2::ZERO, fit),
        Some(ViewCommand::ZoomOut) => state.view.zoom_by(0.8, Vec2::ZERO, fit),
        Some(ViewCommand::Fit) => state.view = ImageView::default(),
        Some(ViewCommand::ActualSize) => state.view.actual_size(fit),
        None => {}
    }

    let response = ui.interact(rect, id, Sense::click_and_drag());
    if response.hovered() {
        let (scroll, pinch, pointer) = ui.input(|input| {
            (
                input.smooth_scroll_delta.y,
                input.zoom_delta(),
                input.pointer.hover_pos(),
            )
        });
        let factor = pinch * (scroll * 0.004).exp();
        if (factor - 1.0).abs() > 1e-4
            && let Some(pointer) = pointer
        {
            state.view.zoom_by(factor, pointer - rect.center(), fit);
        }
    }
    if response.double_clicked() {
        state.view = ImageView::default();
    }
    let space = response.hovered()
        && ui.input(|input| input.key_down(egui::Key::Space))
        && ui.memory(|memory| memory.focused().is_none());
    let crop_tool = setup.editable && setup.tool == Tool::Crop && !space;
    let panning = response.dragged_by(PointerButton::Secondary)
        || response.dragged_by(PointerButton::Middle)
        || (response.dragged_by(PointerButton::Primary) && !crop_tool);
    if panning {
        state.view.pan += response.drag_delta();
    }
    let on_screen = size * fit * state.view.zoom;
    state.view.clamp_pan(rect.size(), on_screen);
    state.last_scale = fit * state.view.zoom;
    let image_rect = state.view.image_rect(rect, size);

    if setup.cutout {
        checkerboard(&painter, image_rect.intersect(rect));
    }
    painter.image(
        texture,
        image_rect,
        Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
        Color32::WHITE,
    );

    let to_normalized = |point: Pos2| {
        let relative = (point - image_rect.min) / image_rect.size();
        pos2(relative.x, relative.y)
    };
    let to_screen = |[left, top, right, bottom]: [f32; 4]| {
        Rect::from_min_max(
            image_rect.min + image_rect.size() * vec2(left, top),
            image_rect.min + image_rect.size() * vec2(right, bottom),
        )
    };

    let mut changed = None;
    let mut crop = setup.crop;
    if crop_tool {
        let bounds = to_screen(crop.unwrap_or([0.0, 0.0, 1.0, 1.0]));
        let handle_at = |pointer: Pos2| {
            let handle = hit_crop_handle(bounds, pointer, 8.0);
            if crop.is_none() && handle == CropHandle::Move {
                CropHandle::New
            } else {
                handle
            }
        };
        if response.drag_started_by(PointerButton::Primary)
            && let Some(pointer) = response.interact_pointer_pos()
        {
            state.crop_drag = Some(CropDrag {
                photo: setup.photo,
                handle: handle_at(pointer),
                start: crop.unwrap_or([0.0, 0.0, 1.0, 1.0]),
                anchor: to_normalized(pointer),
            });
        }
        if let Some(drag) = state.crop_drag
            && drag.photo == setup.photo
            && response.dragged_by(PointerButton::Primary)
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let next = drag_crop(drag.handle, drag.start, drag.anchor, to_normalized(pointer));
            let next = furniture_workshop::normalized_crop(next);
            crop = next;
            changed = Some(next);
            ui.ctx().set_cursor_icon(drag.handle.cursor());
        } else if response.hovered()
            && !response.dragged()
            && let Some(pointer) = response.hover_pos()
        {
            ui.ctx().set_cursor_icon(handle_at(pointer).cursor());
        }
        if response.drag_stopped() {
            state.crop_drag = None;
        }
    } else if response.hovered() && setup.editable {
        ui.ctx().set_cursor_icon(if panning {
            CursorIcon::Grabbing
        } else {
            CursorIcon::Grab
        });
    }

    if let Some(crop) = crop {
        paint_crop(
            &painter,
            image_rect,
            to_screen(crop),
            size * vec2(crop[2] - crop[0], crop[3] - crop[1]),
            crop_tool,
        );
    } else if crop_tool {
        paint_handles(&painter, image_rect.intersect(rect.shrink(1.0)), 0.55);
    }

    // The pixel size shares the bottom edge with the zoom controls, so it
    // only shows when both fit.
    if rect.width() >= 420.0 {
        let label = format!("{} × {} px", size.x, size.y);
        let galley = painter.layout_no_wrap(label, FontId::proportional(11.0), ink::canvas_text());
        let badge_rect = Rect::from_min_size(
            pos2(rect.left() + 10.0, rect.bottom() - galley.size().y - 16.0),
            galley.size() + vec2(10.0, 6.0),
        );
        painter.rect_filled(
            badge_rect,
            CornerRadius::same(4),
            Color32::from_black_alpha(150),
        );
        painter.galley(badge_rect.min + vec2(5.0, 3.0), galley, ink::canvas_text());
    }
    changed
}

/// Zoom controls floating over the bottom-right corner of a photo canvas.
/// Returns the button the user clicked.
fn zoom_overlay(ui: &mut Ui, canvas: Rect, salt: &str, scale: f32) -> Option<ViewCommand> {
    let percent = format!("{:.0}%", scale * 100.0);
    let items = [
        (
            "−",
            "Zoom out (scroll down)",
            Some(ViewCommand::ZoomOut),
            26.0,
        ),
        (percent.as_str(), "Zoom", None, 46.0),
        ("+", "Zoom in (scroll up)", Some(ViewCommand::ZoomIn), 26.0),
        (
            "Fit",
            "Fit the whole photo (double-click)",
            Some(ViewCommand::Fit),
            34.0,
        ),
        ("1:1", "Actual pixels", Some(ViewCommand::ActualSize), 34.0),
    ];
    let height = 28.0;
    let width = items.iter().map(|item| item.3).sum::<f32>() + 8.0;
    let bar = Rect::from_min_size(
        canvas.right_bottom() - vec2(width + 10.0, height + 10.0),
        vec2(width, height),
    );
    if bar.left() < canvas.left() + 10.0 || bar.top() < canvas.top() + 10.0 {
        return None;
    }
    let painter = ui.painter_at(canvas);
    painter.rect_filled(bar, CornerRadius::same(6), Color32::from_black_alpha(170));
    let mut clicked = None;
    let mut x = bar.left() + 4.0;
    for (index, (label, tip, command, item_width)) in items.into_iter().enumerate() {
        let rect = Rect::from_min_size(pos2(x, bar.top() + 3.0), vec2(item_width, height - 6.0));
        x += item_width;
        if let Some(command) = command {
            let response = ui
                .interact(rect, Id::new((salt, index)), Sense::click())
                .on_hover_text(tip)
                .on_hover_cursor(CursorIcon::PointingHand);
            if response.hovered() {
                painter.rect_filled(rect, CornerRadius::same(4), Color32::from_white_alpha(40));
            }
            if response.clicked() {
                clicked = Some(command);
            }
        }
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(if command.is_some() { 13.0 } else { 11.5 }),
            ink::canvas_text(),
        );
    }
    clicked
}

fn checkerboard(painter: &egui::Painter, area: Rect) {
    if !area.is_positive() {
        return;
    }
    let tile = 12.0;
    painter.rect_filled(area, CornerRadius::ZERO, Color32::from_gray(0xf2));
    let columns = (area.width() / tile).ceil() as i32;
    let rows = (area.height() / tile).ceil() as i32;
    for row in 0..rows {
        for column in 0..columns {
            if (row + column) % 2 == 0 {
                continue;
            }
            let min = area.min + vec2(column as f32 * tile, row as f32 * tile);
            let cell = Rect::from_min_size(min, Vec2::splat(tile)).intersect(area);
            painter.rect_filled(cell, CornerRadius::ZERO, Color32::from_gray(0xd4));
        }
    }
}

fn paint_handles(painter: &egui::Painter, rect: Rect, alpha: f32) {
    let fill = Color32::WHITE.gamma_multiply(alpha);
    let stroke = Stroke::new(1.5, ink::crop().gamma_multiply(alpha));
    for point in [
        rect.left_top(),
        rect.center_top(),
        rect.right_top(),
        rect.right_center(),
        rect.right_bottom(),
        rect.center_bottom(),
        rect.left_bottom(),
        rect.left_center(),
    ] {
        let handle = Rect::from_center_size(point, Vec2::splat(9.0));
        painter.rect(
            handle,
            CornerRadius::same(2),
            fill,
            stroke,
            StrokeKind::Middle,
        );
    }
}

fn paint_crop(painter: &egui::Painter, image: Rect, crop: Rect, pixels: Vec2, handles: bool) {
    let shade = Color32::from_black_alpha(150);
    for band in [
        Rect::from_min_max(image.min, pos2(image.right(), crop.top())),
        Rect::from_min_max(pos2(image.left(), crop.bottom()), image.max),
        Rect::from_min_max(
            pos2(image.left(), crop.top()),
            pos2(crop.left(), crop.bottom()),
        ),
        Rect::from_min_max(
            pos2(crop.right(), crop.top()),
            pos2(image.right(), crop.bottom()),
        ),
    ] {
        if band.is_positive() {
            painter.rect_filled(band, CornerRadius::ZERO, shade);
        }
    }
    let thirds = Stroke::new(1.0, Color32::from_white_alpha(70));
    for fraction in [1.0 / 3.0, 2.0 / 3.0] {
        let x = crop.left() + crop.width() * fraction;
        let y = crop.top() + crop.height() * fraction;
        painter.line_segment([pos2(x, crop.top()), pos2(x, crop.bottom())], thirds);
        painter.line_segment([pos2(crop.left(), y), pos2(crop.right(), y)], thirds);
    }
    painter.rect_stroke(
        crop,
        CornerRadius::ZERO,
        Stroke::new(2.0, ink::crop()),
        StrokeKind::Middle,
    );
    if handles {
        paint_handles(painter, crop, 1.0);
    }
    let label = format!("{:.0} × {:.0} px", pixels.x.round(), pixels.y.round());
    let galley = painter.layout_no_wrap(label, FontId::proportional(11.0), ink::on_crop());
    let above = crop.top() - galley.size().y - 8.0;
    let top = if above > image.top().max(painter.clip_rect().top()) {
        above
    } else {
        crop.top() + 6.0
    };
    let rect = Rect::from_min_size(pos2(crop.left(), top), galley.size() + vec2(10.0, 4.0));
    painter.rect_filled(rect, CornerRadius::same(3), ink::crop().gamma_multiply(0.9));
    painter.galley(rect.min + vec2(5.0, 2.0), galley, ink::on_crop());
}

// -- center column: 3D model and the large photo viewer --------------------

impl WorkshopWindow {
    fn model_tab(&mut self, ui: &mut Ui, controller: &mut FurnitureWorkshopController) {
        let generating = controller.job_kind() == Some(JobKind::Generation);
        let has_model = controller.asset().is_some();
        if has_model {
            ui.horizontal(|ui| {
                if ui
                    .button("Reset view")
                    .on_hover_text("Back to the default three-quarter view")
                    .clicked()
                {
                    controller.reset_view();
                }
                if ui
                    .checkbox(&mut controller.preview.textured, "Textures")
                    .changed()
                {
                    controller.invalidate_preview();
                }
            });
            ui.add_space(6.0);
        }
        let area = ui.available_rect_before_wrap();
        let summary_height = if has_model { 28.0 } else { 0.0 };
        let canvas = Rect::from_min_max(
            area.min,
            pos2(
                area.right(),
                (area.bottom() - summary_height).max(area.top() + 160.0),
            ),
        );
        let painter = ui.painter_at(canvas);
        painter.rect_filled(canvas, CornerRadius::same(8), ink::viewport());

        if has_model {
            let response = ui
                .interact(
                    canvas,
                    Id::new("workshop_model_canvas"),
                    Sense::click_and_drag(),
                )
                .on_hover_text("Drag to orbit · scroll to zoom · double-click to reset");
            if response.dragged() {
                let delta = response.drag_delta();
                controller.orbit(delta.x * 0.01, -delta.y * 0.01);
                self.preview_interaction = Some(Instant::now());
            }
            if response.hovered() {
                let (scroll, pinch) =
                    ui.input(|input| (input.smooth_scroll_delta.y, input.zoom_delta()));
                let factor = pinch * (scroll * 0.003).exp();
                if (factor - 1.0).abs() > 1e-4 {
                    controller.zoom(factor);
                    self.preview_interaction = Some(Instant::now());
                }
                ui.ctx().set_cursor_icon(if response.dragged() {
                    CursorIcon::Grabbing
                } else {
                    CursorIcon::Grab
                });
            }
            if response.double_clicked() {
                controller.reset_view();
            }
            let interacting = self
                .preview_interaction
                .is_some_and(|at| at.elapsed() < PREVIEW_SETTLE);
            if !interacting && self.preview_interaction.take().is_some() {
                controller.invalidate_preview();
            } else if interacting {
                ui.ctx()
                    .request_repaint_after_for(PREVIEW_SETTLE, egui::ViewportId::ROOT);
            }
            let (width, height) =
                preview_resolution(canvas.size() * ui.ctx().pixels_per_point(), interacting);
            controller.set_preview_size(width, height);
            if (controller.preview_is_stale() || self.preview_texture.is_none())
                && let Some(image) = controller.refresh_preview()
            {
                {
                    let color = egui::ColorImage::from_rgba_unmultiplied(
                        [image.width() as usize, image.height() as usize],
                        image.as_raw(),
                    );
                    match &mut self.preview_texture {
                        Some(texture) => texture.set(color, egui::TextureOptions::LINEAR),
                        None => {
                            self.preview_texture = Some(ui.ctx().load_texture(
                                "furniture_workshop_preview",
                                color,
                                egui::TextureOptions::LINEAR,
                            ));
                        }
                    }
                }
            }
            if let Some(texture) = &self.preview_texture {
                let size = texture.size_vec2();
                let scale = (canvas.width() / size.x).min(canvas.height() / size.y);
                painter.image(
                    texture.id(),
                    Rect::from_center_size(canvas.center(), size * scale),
                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            if generating {
                let strip = Rect::from_min_size(
                    canvas.min + vec2(10.0, 10.0),
                    vec2(canvas.width() - 20.0, 30.0),
                );
                painter.rect_filled(strip, CornerRadius::same(5), Color32::from_black_alpha(170));
                painter.text(
                    strip.left_center() + vec2(12.0, 0.0),
                    Align2::LEFT_CENTER,
                    "Generating a new model…",
                    FontId::proportional(12.0),
                    Color32::WHITE,
                );
            }
        } else if generating {
            let progress = controller.progress().cloned().unwrap_or_default();
            let center = canvas.center();
            egui::Spinner::new()
                .size(48.0)
                .color(ink::accent())
                .paint_at(
                    ui,
                    Rect::from_center_size(center - vec2(0.0, 60.0), Vec2::splat(48.0)),
                );
            painter.text(
                center,
                Align2::CENTER_CENTER,
                format!("Generating with {}", controller.backend.label()),
                FontId::proportional(18.0),
                ink::title(),
            );
            painter.text(
                center + vec2(0.0, 26.0),
                Align2::CENTER_CENTER,
                progress.message(),
                FontId::proportional(13.0),
                ink::label(),
            );
            let bar = Rect::from_center_size(
                center + vec2(0.0, 56.0),
                vec2(320.0_f32.min(canvas.width() - 40.0), 18.0),
            );
            let progress_bar = progress.fraction().map_or_else(
                || egui::ProgressBar::new(0.0).animate(true),
                |fraction| egui::ProgressBar::new(fraction).show_percentage(),
            );
            ui.put(bar, progress_bar);
            let elapsed = controller
                .elapsed()
                .map(format_duration)
                .unwrap_or_default();
            painter.text(
                center + vec2(0.0, 86.0),
                Align2::CENTER_CENTER,
                format!("{elapsed} elapsed"),
                FontId::proportional(12.0),
                ink::muted(),
            );
        } else {
            let center = canvas.center();
            painter.text(
                center - vec2(0.0, 14.0),
                Align2::CENTER_CENTER,
                "No 3D model yet",
                FontId::proportional(18.0),
                ink::title(),
            );
            painter.text(
                center + vec2(0.0, 14.0),
                Align2::CENTER_CENTER,
                "Add photos, then press Generate on the left.",
                FontId::proportional(13.0),
                ink::muted(),
            );
        }
        ui.advance_cursor_after_rect(canvas);

        if let Some(summary) = controller.summary() {
            let glb = controller.generated_glb_bytes();
            ui.add_space(6.0);
            let mut details = format!(
                "{} vertices · {} texture(s)",
                summary.vertices, summary.textures
            );
            if glb > 0 {
                details.push_str(&format!(" · {} GLB", format_bytes(glb as u64)));
            }
            details.push_str(&format!(
                "\nGenerated in {} with {}",
                format_duration(summary.elapsed),
                summary.generator.as_deref().unwrap_or(&summary.backend)
            ));
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} triangles · {} material(s)",
                        summary.triangles, summary.materials
                    ))
                    .small()
                    .color(ink::muted()),
                )
                .on_hover_text(details);
                if !summary.notes.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("⚠ {} note(s)", summary.notes.len()))
                                .small()
                                .color(ink::warning()),
                        )
                        .on_hover_text(summary.notes.join("\n"));
                    });
                }
            });
        }
    }

    /// The large, separately resizable photo viewer.
    fn show_viewer(
        &mut self,
        ctx: &egui::Context,
        controller: &mut FurnitureWorkshopController,
        actions: &mut Vec<WorkshopAction>,
    ) {
        let count = controller.photos().len();
        if count == 0 {
            self.viewer_open = false;
            return;
        }
        let mut open = true;
        dialog_theme::window("Photo viewer")
            .fill(ink::background())
            .id(Id::new(VIEWER_WINDOW_ID))
            .open(&mut open)
            .resizable(true)
            .default_size([980.0, 740.0])
            .min_size([640.0, 480.0])
            .show(ctx, |ui| {
                apply_theme(ui);
                let full = ui.available_rect_before_wrap();
                let mut body = child_ui(ui, full, "workshop_viewer_body");
                self.viewer_body(&mut body, controller, actions);
                ui.advance_cursor_after_rect(full);
            });
        if !open {
            self.viewer_open = false;
            forget_title_bar_theme(ctx, VIEWER_WINDOW_ID);
        }
    }

    fn viewer_body(
        &mut self,
        ui: &mut Ui,
        controller: &mut FurnitureWorkshopController,
        actions: &mut Vec<WorkshopAction>,
    ) {
        let count = controller.photos().len();
        let idle = controller.job_kind().is_none();
        let showing_cutout = self.layer == Layer::Cutout && controller.prepared_photos().is_some();
        let editable = !showing_cutout && idle;
        if ui.memory(|memory| memory.focused().is_none()) {
            let (previous, next) = ui.input(|input| {
                (
                    input.key_pressed(egui::Key::ArrowLeft),
                    input.key_pressed(egui::Key::ArrowRight),
                )
            });
            if previous {
                self.selected = (self.selected + count - 1) % count;
            }
            if next {
                self.selected = (self.selected + 1) % count;
            }
        }
        let index = self.selected.min(count - 1);
        let crop = controller.photos()[index].crop;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(count > 1, egui::Button::new("<"))
                .on_hover_text("Previous photo (Left arrow)")
                .clicked()
            {
                self.selected = (index + count - 1) % count;
            }
            ui.label(RichText::new(format!("{} / {count}", index + 1)).strong())
                .on_hover_text(&controller.photos()[index].name);
            if ui
                .add_enabled(count > 1, egui::Button::new(">"))
                .on_hover_text("Next photo (Right arrow)")
                .clicked()
            {
                self.selected = (index + 1) % count;
            }
            ui.separator();
            ui.add_enabled_ui(editable, |ui| {
                for (tool, label, tip) in [
                    (
                        Tool::Crop,
                        "Crop",
                        "Drag a box around the furniture.\nRight-drag or Space+drag pans.",
                    ),
                    (Tool::Pan, "Pan", "Drag to move around a zoomed photo"),
                ] {
                    if ui
                        .add(egui::Button::selectable(self.tool == tool, label))
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.tool = tool;
                    }
                }
                if ui
                    .add_enabled(crop.is_some(), egui::Button::new("Reset crop"))
                    .on_hover_text("Use the whole photo")
                    .clicked()
                {
                    controller.set_crop(index, None);
                }
            });
            if controller.prepared_photos().is_some() {
                ui.separator();
                for (layer, label) in [(Layer::Original, "Original"), (Layer::Cutout, "Cutout")] {
                    if ui
                        .add(egui::Button::selectable(self.layer == layer, label))
                        .clicked()
                    {
                        self.layer = layer;
                    }
                }
            }
        });
        ui.add_space(6.0);
        let canvas = ui.available_rect_before_wrap();
        let photo = displayed_photo(controller, index, showing_cutout);
        let image = canvas_image(&mut self.cache, ui.ctx(), photo);
        let changed = photo_canvas(
            ui,
            canvas,
            Id::new("workshop_viewer_canvas"),
            &mut self.viewer,
            CanvasSetup {
                tool: self.tool,
                photo: index,
                cutout: showing_cutout,
                crop: if showing_cutout { None } else { crop },
                editable,
            },
            image,
        );
        if let Some(crop) = changed {
            controller.set_crop(index, crop);
        }
        if let Some(command) =
            zoom_overlay(ui, canvas, "workshop_viewer_zoom", self.viewer.last_scale)
        {
            self.viewer.pending = Some(command);
            ui.ctx().request_repaint();
        }
        ui.advance_cursor_after_rect(canvas);
        let _ = actions;
    }
}

/// Picks the software preview resolution for a canvas of `pixels`, halved
/// while the user is orbiting so dragging stays fluid.
#[must_use]
fn preview_resolution(pixels: Vec2, interacting: bool) -> (u32, u32) {
    let limit = 896.0;
    let scale = (limit / pixels.x.max(pixels.y).max(1.0)).min(1.0);
    let mut size = pixels * scale;
    if interacting {
        size *= 0.5;
    }
    let quantize = |value: f32| ((value / 32.0).round() * 32.0).clamp(64.0, limit) as u32;
    (quantize(size.x), quantize(size.y))
}

// -- center column: info ---------------------------------------------------

fn info_section(ui: &mut Ui, title: &str, lines: &[&str]) {
    ui.label(RichText::new(title).strong().size(13.0).color(ink::title()));
    ui.add_space(2.0);
    for line in lines {
        ui.horizontal_top(|ui| {
            ui.label(RichText::new("•").color(ink::muted()));
            ui.add(egui::Label::new(RichText::new(*line).color(ink::label())).wrap());
        });
    }
    ui.add_space(12.0);
}

/// Everything explanatory that the rest of the window leaves to tooltips.
fn info_tab(ui: &mut Ui, controller: &FurnitureWorkshopController) {
    let rect = ui.available_rect_before_wrap();
    let mut inner = child_ui(ui, rect, "workshop_info");
    egui::Frame::new()
        .fill(ink::card())
        .stroke(Stroke::new(1.0, ink::border()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(14))
        .show(&mut inner, |ui| {
            ui.set_min_size(ui.available_size());
            egui::ScrollArea::vertical()
                .id_salt("workshop_info_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    info_section(
                        ui,
                        "How it works",
                        &[
                            "Pick an AI model and add photos of one piece of furniture.",
                            "Crop each photo around the piece to leave out labels, arrows and other objects.",
                            "Prepare cutouts: the backgrounds are removed so you can check them before the long 3D step.",
                            "Generate the 3D model. It runs on this computer's GPU and takes a few minutes; you can keep designing meanwhile.",
                            "Name the piece, adjust its size and materials, then press Add to furniture.",
                            "The stepper at the top shows the live state of every step; hover a step for details.",
                        ],
                    );
                    let trellis = BackendKind::NativeTrellis2;
                    let hunyuan = BackendKind::NativeHunyuan3d;
                    info_section(
                        ui,
                        trellis.label(),
                        &[
                            "Best with one clear photo, ideally a three-quarter view.",
                            "Only the first photo is used. Produces realistic PBR materials.",
                            trellis.license_note(),
                        ],
                    );
                    info_section(
                        ui,
                        hunyuan.label(),
                        &[
                            "Best with 2–5 photos of the same piece.",
                            "Front, side and back views shape the model; appearance references only guide the paint. Set each photo's view in the Photos tab.",
                            hunyuan.license_note(),
                        ],
                    );
                    info_section(
                        ui,
                        "Good photos",
                        &[
                            "Show the whole piece, with nothing covering it.",
                            "A plain background and soft, even light work best.",
                            "PNG, JPEG, WebP, AVIF, GIF and BMP are supported, up to 5 photos.",
                        ],
                    );
                    info_section(
                        ui,
                        "Photo controls",
                        &[
                            "Crop tool: drag a box; drag its edges or corners to adjust it.",
                            "Scroll to zoom, right-drag or Space+drag to pan, double-click to fit.",
                            "Enlarge opens the photo in its own resizable window; Left and Right arrows switch photos there.",
                            "After preparing cutouts, switch between Original and Cutout to check what the AI model will see.",
                        ],
                    );
                    info_section(
                        ui,
                        "3D model controls",
                        &["Drag to orbit, scroll to zoom, double-click to reset the view."],
                    );
                    info_section(
                        ui,
                        "Add to furniture",
                        &[
                            "Convert model: the GLB is converted to OBJ/MTL/PNG and the catalog icon is rendered.",
                            "Write .sh3f library: the furniture library is written; the original GLB is kept inside.",
                            "Add to catalog: the piece appears in the Furniture Catalog, ready to place.",
                            "Save GLB… keeps a copy of the model exactly as the AI generated it.",
                        ],
                    );
                    if !controller.backend.is_native() {
                        info_section(
                            ui,
                            controller.backend.label(),
                            &[
                                "Runs as a separate local model server; start it from the AI model card.",
                                controller.backend.license_note(),
                            ],
                        );
                    }
                });
        });
    ui.advance_cursor_after_rect(rect);
}

// -- right column: catalog entry, size, materials, add to furniture --------

impl WorkshopWindow {
    fn right_column(
        &mut self,
        ui: &mut Ui,
        controller: &mut FurnitureWorkshopController,
        categories: &[String],
        actions: &mut Vec<WorkshopAction>,
    ) {
        pinned_footer_column(
            ui,
            "workshop_right",
            &mut self.right_footer,
            &mut (controller, actions),
            |ui, (controller, actions)| {
                let idle = controller.job_kind().is_none() && !controller.is_exporting();
                ui.add_enabled_ui(idle, |ui| {
                    entry_card(ui, controller, categories);
                    if controller.asset().is_some() {
                        size_card(ui, controller);
                        materials_card(ui, controller, actions);
                    }
                });
            },
            |ui, (controller, actions)| add_card(ui, controller, actions),
        );
    }
}

/// A form row: a fixed-width label, then a widget that fills the rest.
fn form_row<R>(ui: &mut Ui, label: &str, add_contents: impl FnOnce(&mut Ui, f32) -> R) -> R {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2(64.0, dialog_theme::FIELD_HEIGHT),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_width(64.0);
                ui.label(RichText::new(label).color(ink::label()));
            },
        );
        let width = ui.available_width();
        add_contents(ui, width)
    })
    .inner
}

fn entry_card(ui: &mut Ui, controller: &mut FurnitureWorkshopController, categories: &[String]) {
    card(ui, "Catalog entry", |ui| {
        let missing = controller.name.trim().is_empty();
        let has_model = controller.asset().is_some();
        form_row(ui, "Name", |ui, width| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut controller.name)
                    .hint_text("e.g. Oak armchair")
                    .desired_width(width),
            );
            if missing && has_model && !response.has_focus() {
                ui.painter().rect_stroke(
                    response.rect.expand(1.0),
                    CornerRadius::same(3),
                    Stroke::new(1.0, ink::warning()),
                    StrokeKind::Outside,
                );
            }
            response.on_hover_text("How the piece appears in the Furniture Catalog (required)");
        });
        form_row(ui, "Creator", |ui, width| {
            ui.add(
                egui::TextEdit::singleline(&mut controller.creator)
                    .hint_text("Optional")
                    .desired_width(width),
            );
        });
        form_row(ui, "Category", |ui, width| {
            egui::ComboBox::from_id_salt("workshop_category")
                .width(width)
                .selected_text(controller.category.clone())
                .show_ui(ui, |ui| {
                    for category in categories {
                        ui.selectable_value(&mut controller.category, category.clone(), category);
                    }
                });
        });
    });
}

fn size_card(ui: &mut Ui, controller: &mut FurnitureWorkshopController) {
    card(ui, "Size", |ui| {
        let has_model = controller.asset().is_some();
        if !has_model {
            return;
        }
        let mut dimensions = [
            ("Width", controller.dimensions.width),
            ("Depth", controller.dimensions.depth),
            ("Height", controller.dimensions.height),
        ];
        let mut changed = None;
        egui::Grid::new("workshop_size_grid")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                for (axis, (label, value)) in dimensions.iter_mut().enumerate() {
                    ui.label(*label);
                    if ui
                        .add(
                            egui::DragValue::new(value)
                                .range(1.0..=10_000.0)
                                .speed(0.5)
                                .max_decimals(1)
                                .suffix(" cm"),
                        )
                        .changed()
                    {
                        changed = Some((axis, *value));
                    }
                    ui.end_row();
                }
            });
        match changed {
            Some((0, value)) => controller.set_width(value),
            Some((1, value)) => controller.set_depth(value),
            Some((_, value)) => controller.set_height(value),
            None => {}
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut controller.proportional, "Keep proportions");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("Reset")
                    .on_hover_text("Back to the proportions of the generated model")
                    .clicked()
                {
                    controller.reset_dimensions();
                }
            });
        });
    });
}

fn materials_card(
    ui: &mut Ui,
    controller: &mut FurnitureWorkshopController,
    actions: &mut Vec<WorkshopAction>,
) {
    card(ui, "Materials", |ui| {
        let count = controller.materials().len();
        if count == 0 {
            hint(ui, "This model has no materials.");
            return;
        }
        controller.selected_material = controller.selected_material.min(count - 1);
        egui::ScrollArea::vertical()
            .id_salt("workshop_materials_list")
            .max_height(120.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let mut clicked = None;
                for (index, material) in controller.materials().iter().enumerate() {
                    let [r, g, b, _] = material.base_color();
                    let swatch = Color32::from_rgb(
                        (r * 255.0).round() as u8,
                        (g * 255.0).round() as u8,
                        (b * 255.0).round() as u8,
                    );
                    let selected = index == controller.selected_material;
                    let response = ui
                        .horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                            ui.painter().rect(
                                rect,
                                CornerRadius::same(3),
                                swatch,
                                Stroke::new(1.0, ink::field_border()),
                                StrokeKind::Inside,
                            );
                            let mut label = material.name.clone();
                            if material.diffuse_texture.is_some() {
                                label.push_str("  · textured");
                            }
                            ui.add(egui::Button::selectable(selected, label))
                        })
                        .inner;
                    if response.clicked() {
                        clicked = Some(index);
                    }
                }
                if let Some(index) = clicked {
                    controller.selected_material = index;
                }
            });
        ui.separator();
        let index = controller.selected_material;
        let material = controller.materials()[index].clone();
        let [r, g, b, _] = material.base_color();
        let mut color = [r, g, b];
        let mut metallic = material.metallic;
        let mut roughness = material.roughness;
        let mut opacity = material.opacity;
        let texture = material
            .diffuse_texture
            .and_then(|texture| controller.asset()?.textures.get(texture))
            .map(|texture| texture.name.clone());
        let mut edits = (false, false, false);
        egui::Grid::new("workshop_material_grid")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label(if texture.is_some() { "Tint" } else { "Colour" });
                edits.0 = ui.color_edit_button_rgb(&mut color).changed();
                ui.end_row();
                ui.label("Metallic");
                edits.1 |= ui
                    .add(egui::Slider::new(&mut metallic, 0.0..=1.0))
                    .changed();
                ui.end_row();
                ui.label("Roughness");
                edits.1 |= ui
                    .add(egui::Slider::new(&mut roughness, 0.0..=1.0))
                    .changed();
                ui.end_row();
                ui.label("Opacity");
                edits.2 = ui.add(egui::Slider::new(&mut opacity, 0.0..=1.0)).changed();
                ui.end_row();
                ui.label("Texture");
                ui.horizontal(|ui| {
                    if ui
                        .button(if texture.is_some() {
                            "Replace…"
                        } else {
                            "Add…"
                        })
                        .clicked()
                    {
                        actions.push(WorkshopAction::PickTexture(index));
                    }
                    if ui
                        .add_enabled(texture.is_some(), egui::Button::new("Remove"))
                        .clicked()
                    {
                        controller.clear_material_texture(index);
                    }
                });
                ui.end_row();
            });
        if let Some(texture) = &texture {
            ui.add(egui::Label::new(RichText::new(texture).small().color(ink::muted())).truncate());
        }
        if edits.0 {
            controller.edit_material(index, |material| material.set_base_color(color));
        }
        if edits.1 {
            controller.edit_material(index, |material| material.set_physical(metallic, roughness));
        }
        if edits.2 {
            controller.edit_material(index, |material| material.opacity = opacity);
        }
    });
}

/// The states of the three export rows: convert, write the library, catalog.
fn export_checklist(pipeline: &[PipelineStatus], export: Option<ExportStage>) -> [StepState; 3] {
    let state_of = |step| {
        pipeline
            .iter()
            .find(|status| status.step == step)
            .map_or(StepState::Waiting, |status| status.state.clone())
    };
    let library = state_of(PipelineStep::Library);
    let catalog = state_of(PipelineStep::Catalog);
    let running = StepState::Running { fraction: None };
    let idle = |state: &StepState| match state {
        StepState::ActionNeeded => StepState::Waiting,
        other => other.clone(),
    };
    match export {
        Some(ExportStage::Converting) => [running, StepState::Waiting, StepState::Waiting],
        Some(ExportStage::WritingLibrary) => [StepState::Done, running, StepState::Waiting],
        Some(ExportStage::Importing) => [StepState::Done, StepState::Done, running],
        None => [idle(&library), idle(&library), catalog],
    }
}

fn add_card(
    ui: &mut Ui,
    controller: &FurnitureWorkshopController,
    actions: &mut Vec<WorkshopAction>,
) {
    let pipeline = controller.pipeline();
    let export = controller.export_progress();
    let states = export_checklist(&pipeline, export.map(|(stage, _)| stage));
    let exported = controller.exported();
    let enabled = controller.can_add_to_catalog();
    footer_card(ui, enabled, |ui| {
        let rows = [
            (
                "Convert model",
                "Convert the GLB to OBJ/MTL/PNG and render the catalog icon",
            ),
            (
                "Write .sh3f library",
                "Package the furniture library; the original GLB is kept inside",
            ),
            ("Add to catalog", "Add the piece to the Furniture Catalog"),
        ];
        for (number, ((label, tip), state)) in rows.iter().zip(states.iter()).enumerate() {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                paint_state_icon(ui, rect.center(), 8.0, state, number + 1);
                let color = match state {
                    StepState::Waiting | StepState::Skipped => ink::muted(),
                    StepState::Failed => ink::error(),
                    _ => ink::label(),
                };
                ui.add(egui::Label::new(RichText::new(*label).color(color)).truncate())
                    .on_hover_text(format!("{tip}\n{}", state_word(state)));
            });
        }
        if let Some(failed) = pipeline.iter().find(|status| {
            matches!(status.step, PipelineStep::Library | PipelineStep::Catalog)
                && status.state == StepState::Failed
        }) {
            ui.add(
                egui::Label::new(RichText::new(&failed.detail).small().color(ink::error()))
                    .truncate(),
            )
            .on_hover_text(&failed.detail);
        }
        ui.add_space(8.0);
        let label = if let Some((stage, elapsed)) = export {
            format!(
                "{}… {}",
                match stage {
                    ExportStage::Converting => "Converting",
                    ExportStage::WritingLibrary => "Writing library",
                    ExportStage::Importing => "Adding",
                },
                format_duration(elapsed)
            )
        } else if exported.is_some_and(|record| record.imported) {
            if controller.export_is_stale() {
                "Add updated copy".to_owned()
            } else {
                "Add another copy".to_owned()
            }
        } else {
            "Add to furniture".to_owned()
        };
        let reason = if controller.asset().is_none() {
            "Generate a 3D model first"
        } else if controller.name.trim().is_empty() {
            "Give the piece a name first"
        } else {
            "Wait for the running job to finish"
        };
        let width = ui.available_width();
        let response = ui.add_enabled_ui(enabled, |ui| {
            themed_primary_button(ui, width, label)
                .on_hover_text("Convert, package and add the model to the Furniture Catalog")
                .on_disabled_hover_text(reason)
        });
        if response.inner.clicked() {
            actions.push(WorkshopAction::AddToFurniture);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if let Some(record) = exported
                && ui
                    .link("Show in folder")
                    .on_hover_text(record.library.display().to_string())
                    .clicked()
            {
                actions.push(WorkshopAction::ShowInFolder(record.library.clone()));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !controller.original_glb().is_empty(),
                        egui::Button::new("Save GLB…").small(),
                    )
                    .on_hover_text("Save the model exactly as the AI generated it")
                    .clicked()
                {
                    actions.push(WorkshopAction::SaveGlb);
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 200.0))
    }

    #[test]
    fn crop_handles_are_found_at_corners_edges_and_inside() {
        let r = rect();
        assert_eq!(
            hit_crop_handle(r, pos2(101.0, 99.0), 6.0),
            CropHandle::TopLeft
        );
        assert_eq!(
            hit_crop_handle(r, pos2(300.0, 200.0), 6.0),
            CropHandle::BottomRight
        );
        assert_eq!(hit_crop_handle(r, pos2(200.0, 102.0), 6.0), CropHandle::Top);
        assert_eq!(
            hit_crop_handle(r, pos2(298.0, 150.0), 6.0),
            CropHandle::Right
        );
        assert_eq!(
            hit_crop_handle(r, pos2(200.0, 150.0), 6.0),
            CropHandle::Move
        );
        assert_eq!(hit_crop_handle(r, pos2(20.0, 20.0), 6.0), CropHandle::New);
    }

    #[test]
    fn moving_a_crop_keeps_it_inside_the_image() {
        let start = [0.1, 0.1, 0.5, 0.5];
        let moved = drag_crop(CropHandle::Move, start, pos2(0.3, 0.3), pos2(0.9, 0.9));
        assert!((moved[2] - 1.0).abs() < 1e-5 && (moved[3] - 1.0).abs() < 1e-5);
        assert!((moved[0] - 0.6).abs() < 1e-5 && (moved[1] - 0.6).abs() < 1e-5);
    }

    #[test]
    fn dragging_an_edge_past_the_opposite_one_keeps_the_crop_ordered() {
        let start = [0.2, 0.2, 0.6, 0.6];
        let flipped = drag_crop(CropHandle::Left, start, pos2(0.2, 0.4), pos2(0.8, 0.4));
        assert!(flipped[0] <= flipped[2]);
        assert!((flipped[0] - 0.6).abs() < 1e-5 && (flipped[2] - 0.8).abs() < 1e-5);
    }

    #[test]
    fn a_new_crop_spans_the_drag() {
        let crop = drag_crop(CropHandle::New, [0.0; 4], pos2(0.7, 0.2), pos2(0.3, 0.9));
        assert_eq!(crop, [0.3, 0.2, 0.7, 0.9]);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_cursor_fixed() {
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let image = vec2(1600.0, 1200.0);
        let mut view = ImageView::default();
        let fit = ImageView::fit_scale(canvas.size(), image);
        let anchor = pos2(600.0, 150.0);
        let before = view.image_rect(canvas, image);
        let uv = (anchor - before.min) / before.size();
        view.zoom_by(2.0, anchor - canvas.center(), fit);
        let after = view.image_rect(canvas, image);
        let moved = after.min + uv * after.size();
        assert!((moved - anchor).length() < 0.01, "{moved:?}");
        view.zoom_by(1.0e-6, Vec2::ZERO, fit);
        assert!((view.zoom - ImageView::MIN_ZOOM).abs() < 1e-6);
    }

    #[test]
    fn image_paths_are_recognised_case_insensitively() {
        assert!(is_image_path(std::path::Path::new("C:/photos/Chair.JPG")));
        assert!(is_image_path(std::path::Path::new("chair.webp")));
        assert!(!is_image_path(std::path::Path::new("chair.glb")));
        assert!(!is_image_path(std::path::Path::new("chair")));
    }

    #[test]
    fn the_export_checklist_follows_the_running_stage() {
        let states = export_checklist(&[], Some(ExportStage::WritingLibrary));
        assert_eq!(states[0], StepState::Done);
        assert!(states[1].is_running());
        assert_eq!(states[2], StepState::Waiting);
    }

    #[test]
    fn preview_resolution_is_quantized_and_halved_while_orbiting() {
        let (width, height) = preview_resolution(vec2(1000.0, 600.0), false);
        assert_eq!(width % 32, 0);
        assert_eq!(height % 32, 0);
        assert!(width <= 896);
        let (small, _) = preview_resolution(vec2(1000.0, 600.0), true);
        assert!(small < width);
    }
}
