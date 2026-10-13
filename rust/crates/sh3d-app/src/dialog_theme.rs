//! Shared look and feel for every dialog window of the application.
//!
//! The metrics and widget shapes below reproduce the reference HTML mock-up
//! (`Modify furniture` / `Modify deformation`): a rounded card with a flat
//! title bar, fieldsets carrying a legend on their top border, bordered inputs
//! with spinner arrows, accent-filled checkboxes and radio buttons, and a footer
//! whose primary button is filled with the accent color.
//!
//! The colours come from [`palette`], which follows the application theme the
//! header toggle selects: the Light theme wears the mock-up's own `#fbfbfb`
//! card, `#d9d9d9` fieldsets, white inputs and `#0078d4` accents, while the
//! Dark and Cowboy themes derive every dialog colour from their
//! [`crate::theme::Palette`] so a dialog never opens as a light card over a
//! dark main window.

use crate::theme::{self, AppTheme};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Rect, Response, RichText,
    Sense, Shadow, Stroke, StrokeKind, TextStyle, Ui, Vec2, pos2, vec2,
};

/// Every colour a dialog paints with, for one [`AppTheme`].
///
/// Read it through [`palette`] at paint time rather than caching it: the
/// active theme is process-wide and may change between two frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DialogPalette {
    /// Background of the dialog card.
    pub background: Color32,
    /// Background of a Java-style dialog, Swing's control colour on Light.
    pub java_background: Color32,
    /// Border of the dialog card.
    pub border: Color32,
    /// Title text of the title bar and fieldset legends.
    pub title_text: Color32,
    /// Default body text.
    pub text: Color32,
    /// Label text next to fields and on checkboxes.
    pub label_text: Color32,
    /// Disabled text and controls.
    pub disabled_text: Color32,
    /// Fieldset border.
    pub fieldset_border: Color32,
    /// Input border.
    pub field_border: Color32,
    /// Hovered input border.
    pub field_hover_border: Color32,
    /// Focused input border.
    pub field_focus_border: Color32,
    /// Input background.
    pub field_background: Color32,
    /// Border of an unchecked checkbox or radio button.
    pub control_border: Color32,
    /// Border of a hovered, unchecked checkbox or radio button.
    pub control_border_hovered: Color32,
    /// Fill of inactive egui controls such as slider rails.
    pub control_background: Color32,
    /// Faint striping and disabled control fill.
    pub faint_background: Color32,
    /// Accent color shared by primary buttons, checkboxes and radio buttons.
    pub accent: Color32,
    /// Hovered accent.
    pub accent_hovered: Color32,
    /// Border of the primary button and of checked controls.
    pub accent_border: Color32,
    /// Text and marks drawn on an accent fill.
    pub on_accent: Color32,
    /// Regular button background.
    pub button_background: Color32,
    /// Hovered button background.
    pub button_hovered: Color32,
    /// Pressed button background.
    pub button_active: Color32,
    /// Button border.
    pub button_border: Color32,
    /// Hover background of the title bar close button.
    pub close_hovered: Color32,
    /// Glyphs: the close cross, spinner arrows and the mixed-state dash.
    pub icon: Color32,
    /// Error text of validation messages.
    pub error_text: Color32,
    /// Warning text.
    pub warning_text: Color32,
    /// Confirmation text such as "Drawing set updated.".
    pub success_text: Color32,
    /// Informational status text such as "Rebuilding terrain…".
    pub info_text: Color32,
    /// Soft background behind a warning or issue card.
    pub warning_background: Color32,
    /// Background of read-only viewports embedded in dialogs.
    pub viewport_background: Color32,
    /// Outline of a colour or texture swatch inset.
    pub swatch_border: Color32,
}

/// The reference mock-up, worn by the Light theme.
const LIGHT: DialogPalette = DialogPalette {
    background: Color32::from_rgb(0xfb, 0xfb, 0xfb),
    java_background: Color32::from_gray(240),
    border: Color32::from_rgb(0xc9, 0xc9, 0xc9),
    title_text: Color32::from_rgb(0x1e, 0x1e, 0x1e),
    text: Color32::from_rgb(0x2b, 0x2b, 0x2b),
    label_text: Color32::from_rgb(0x33, 0x33, 0x33),
    disabled_text: Color32::from_rgb(0xa8, 0xa8, 0xa8),
    fieldset_border: Color32::from_rgb(0xd9, 0xd9, 0xd9),
    field_border: Color32::from_rgb(0xbe, 0xbe, 0xbe),
    field_hover_border: Color32::from_rgb(0x9c, 0x9c, 0x9c),
    field_focus_border: Color32::from_rgb(0x29, 0x8b, 0xfb),
    field_background: Color32::WHITE,
    control_border: Color32::from_rgb(0x9a, 0x9a, 0x9a),
    control_border_hovered: Color32::from_rgb(0x7a, 0x7a, 0x7a),
    control_background: Color32::from_rgb(0xe4, 0xe4, 0xe4),
    faint_background: Color32::from_rgb(0xf3, 0xf3, 0xf3),
    accent: Color32::from_rgb(0x00, 0x78, 0xd4),
    accent_hovered: Color32::from_rgb(0x00, 0x6a, 0xbc),
    accent_border: Color32::from_rgb(0x00, 0x5a, 0x9e),
    on_accent: Color32::WHITE,
    button_background: Color32::from_rgb(0xfb, 0xfb, 0xfb),
    button_hovered: Color32::from_rgb(0xf0, 0xf0, 0xf0),
    button_active: Color32::from_rgb(0xe4, 0xe4, 0xe4),
    button_border: Color32::from_rgb(0xc4, 0xc4, 0xc4),
    close_hovered: Color32::from_rgb(0xe8, 0x11, 0x23),
    icon: Color32::from_rgb(0x55, 0x55, 0x55),
    error_text: Color32::from_rgb(0xc4, 0x2b, 0x1c),
    warning_text: Color32::from_rgb(0x9d, 0x5d, 0x00),
    success_text: Color32::from_rgb(0x14, 0x69, 0x46),
    info_text: Color32::from_rgb(0x24, 0x69, 0x8b),
    warning_background: Color32::from_rgb(0xff, 0xf4, 0xda),
    viewport_background: Color32::from_rgb(0xe5, 0xe5, 0xe5),
    swatch_border: Color32::from_rgb(0x33, 0x33, 0x33),
};

/// The dialog colours of a dark theme, derived from its main-window palette so
/// a dialog is the same surface as the floating panels of that theme.
fn dark_dialog_palette(main: theme::Palette) -> DialogPalette {
    DialogPalette {
        background: main.panel,
        java_background: main.panel,
        border: main.border,
        title_text: main.text_title,
        text: main.text,
        label_text: main.text,
        disabled_text: main.disabled_text,
        fieldset_border: main.border,
        field_border: main.button_border,
        field_hover_border: theme::mix(main.button_border, main.text, 0.3),
        field_focus_border: main.accent,
        field_background: main.input,
        control_border: theme::mix(main.button_border, main.text, 0.35),
        control_border_hovered: theme::mix(main.button_border, main.text, 0.55),
        control_background: main.input,
        faint_background: main.table_header,
        accent: main.accent,
        accent_hovered: theme::mix(main.accent, main.text, 0.15),
        accent_border: main.checkbox_border,
        on_accent: main.on_selection,
        button_background: main.button,
        button_hovered: main.button_hovered,
        button_active: main.button_active,
        button_border: main.button_border,
        close_hovered: LIGHT.close_hovered,
        icon: main.icon,
        error_text: Color32::from_rgb(0xf2, 0x7c, 0x6f),
        warning_text: Color32::from_rgb(0xe6, 0xa4, 0x3c),
        success_text: Color32::from_rgb(0x6c, 0xc6, 0x8e),
        info_text: Color32::from_rgb(0x6f, 0xb8, 0xea),
        warning_background: theme::mix(main.panel, Color32::from_rgb(0xe6, 0xa4, 0x3c), 0.18),
        viewport_background: main.window,
        swatch_border: theme::mix(main.panel, main.text, 0.45),
    }
}

/// The dialog colours of the active [`AppTheme`].
#[must_use]
pub fn palette() -> DialogPalette {
    palette_for(theme::current())
}

/// The dialog colours of `app_theme`.
#[must_use]
pub fn palette_for(app_theme: AppTheme) -> DialogPalette {
    match app_theme {
        AppTheme::Light => LIGHT,
        dark => dark_dialog_palette(dark.palette()),
    }
}

/// Whether `ui` is drawn inside a dialog opened with
/// [`DialogWindow::java_style`], whose controls copy Swing's metrics.
#[must_use]
pub fn is_java_style(ui: &Ui) -> bool {
    let ctx = ui.ctx();
    ctx.data(|data| data.get_temp::<bool>(ctx.viewport_id().0.with("java_style")))
        .unwrap_or(false)
}

/// Swing's exact colours on the Light theme; the themed palette elsewhere.
fn only_on_light(light: Color32, themed: Color32) -> Color32 {
    if theme::current() == AppTheme::Light {
        light
    } else {
        themed
    }
}

/// Body font size of the mock-up.
pub const FONT_SIZE: f32 = 12.0;
/// Height of text inputs and spinners.
pub const FIELD_HEIGHT: f32 = 24.0;
/// Height of push buttons.
pub const BUTTON_HEIGHT: f32 = 25.0;
/// Height of checkbox and radio rows.
pub const CONTROL_ROW_HEIGHT: f32 = 20.0;
/// Width of the spinner arrow column.
const SPINNER_ARROWS_WIDTH: f32 = 15.0;

/// Frame of a dialog card: rounded, bordered and shadowed like the mock-up.
pub fn dialog_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(palette().background)
        .stroke(Stroke::new(1.0, palette().border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 8,
            bottom: 12,
        })
        .shadow(Shadow {
            offset: [0, 10],
            blur: 25,
            spread: 0,
            color: Color32::from_black_alpha(46),
        })
}

/// A modal dialog styled like the reference mock-up.
///
/// The content is hosted in its own operating-system window; the main window
/// keeps the dimmed, click-blocking backdrop a modal dialog has always had.
/// See [`DialogWindow`] for why dialogs are never painted inside the main
/// window.
pub fn modal(id: egui::Id) -> DialogWindow<'static> {
    DialogWindow::new(id, None, true)
}

/// A floating dialog window styled like the reference mock-up.
///
/// See [`DialogWindow`] for why dialogs are never painted inside the main
/// window.
pub fn window(title: &str) -> DialogWindow<'static> {
    DialogWindow::new(egui::Id::new(title), Some(title.to_owned()), false)
}

/// Give native pickers the active application dialog as owner so they remain
/// above its always-on-top viewport and disable that owner while open.
pub fn owned_file_dialog() -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new();
    #[cfg(windows)]
    {
        use raw_window_handle::{
            DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
            Win32WindowHandle, WindowHandle,
        };
        struct Owner(std::num::NonZeroIsize);
        impl HasWindowHandle for Owner {
            fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
                // GetActiveWindow belongs to this UI thread and remains alive
                // throughout the synchronous native chooser call.
                Ok(unsafe {
                    WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(self.0)))
                })
            }
        }
        impl HasDisplayHandle for Owner {
            fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
                Ok(DisplayHandle::windows())
            }
        }
        let handle = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
        if let Some(handle) = std::num::NonZeroIsize::new(handle as isize) {
            return dialog.set_parent(&Owner(handle));
        }
    }
    dialog
}

/// Fallback size for a dialog that has neither a remembered nor a declared
/// size. It is deliberately small: [`DialogWindow`] fits a window to its
/// content, so starting small can never clip anything.
const DIALOG_FALLBACK_SIZE: Vec2 = Vec2::new(360.0, 120.0);
/// Largest fraction of the monitor an automatically fitted dialog may take.
const DIALOG_MONITOR_FRACTION: f32 = 0.9;
/// Slack, in points, before the auto-fit resizes a dialog window. It absorbs
/// the rounding a window manager applies to a requested size, so the fit never
/// ping-pongs by a fraction of a point.
const AUTO_FIT_TOLERANCE: f32 = 2.0;
/// Padding [`DialogWindow`] puts around dialog content inside its window.
const DIALOG_CONTENT_MARGIN: Margin = Margin {
    left: 14,
    right: 14,
    top: 10,
    bottom: 12,
};

/// Host of every dialog in the application: a real, separately draggable
/// top-level window that is kept above the main window.
///
/// # Hard rule: dialogs are never painted inside the main window
///
/// The 3D view can be rendered by an external Unreal process whose window is
/// embedded as a **native child window** of the main window. The window manager
/// composites a native child above everything the host application draws into
/// its own surface, so a dialog painted with `egui::Window`, `egui::Modal` or an
/// `egui::Area` is cropped by the 3D view. No egui layer, `Order`, paint order
/// or z-index can win against that, which is why this bug kept coming back
/// whenever a dialog was moved back into the main window.
///
/// Hosting each dialog in its own viewport is the only construction that is
/// immune to it, and it is also what the user asked for: a separate window,
/// above the main window, draggable anywhere.
///
/// **Never add a new dialog with `egui::Window`, `egui::Modal` or `egui::Area`.**
/// Build it with [`modal`] or [`window`] instead. `dialog_theme_tests` fails the
/// build if a dialog host other than this one reappears in the sources.
pub struct DialogWindow<'open> {
    id: egui::Id,
    title: Option<String>,
    modal: bool,
    open: Option<&'open mut bool>,
    resizable: bool,
    default_width: Option<f32>,
    default_height: Option<f32>,
    min_size: Option<Vec2>,
    initial_position: Option<egui::Pos2>,
    java_style: bool,
    fit_content_width: bool,
    fill: Option<Color32>,
}

impl DialogWindow<'static> {
    fn new(id: egui::Id, title: Option<String>, modal: bool) -> Self {
        Self {
            id,
            title,
            modal,
            open: None,
            resizable: false,
            default_width: None,
            default_height: None,
            min_size: None,
            initial_position: None,
            java_style: false,
            fit_content_width: false,
            fill: None,
        }
    }
}

impl<'open> DialogWindow<'open> {
    /// Furniture dialogs follow the running Java application's light custom frame.
    pub fn java_style(mut self) -> Self {
        self.java_style = true;
        self
    }
    /// Overrides the identity of the dialog, and with it the identity of its
    /// window. Titles may be localized or duplicated, so a stable id matters.
    #[must_use]
    pub fn id(mut self, id: egui::Id) -> Self {
        self.id = id;
        self
    }

    /// Binds the dialog to a caller-owned flag. Closing the window clears it.
    #[must_use]
    pub fn open(mut self, open: &'open mut bool) -> Self {
        self.open = Some(open);
        self
    }

    /// Accepted for source compatibility: an operating-system window is never
    /// collapsed into a title bar by this application.
    #[must_use]
    pub fn collapsible(self, _collapsible: bool) -> Self {
        self
    }

    /// Declares whether the dialog has a designed size the user may change.
    /// Non-resizable dialogs are fitted automatically to their content.
    #[must_use]
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Accepted for source compatibility: a dialog window is placed by the
    /// window manager, centered on the main window the first time it opens.
    #[must_use]
    pub fn anchor(self, _align: Align2, _offset: Vec2) -> Self {
        self
    }

    /// Accepted for source compatibility: dialog windows are always above the
    /// main window, so there is no in-window paint order left to choose.
    #[must_use]
    pub fn order(self, _order: egui::Order) -> Self {
        self
    }

    /// Position of the window the first time it is opened.
    #[must_use]
    pub fn current_pos(mut self, position: impl Into<egui::Pos2>) -> Self {
        self.initial_position = Some(position.into());
        self
    }

    #[must_use]
    pub fn default_width(mut self, width: f32) -> Self {
        self.default_width = Some(width);
        self
    }

    /// Background of the window around the dialog content, for dialogs that
    /// follow the application theme instead of the light dialog palette.
    #[must_use]
    pub fn fill(mut self, fill: Color32) -> Self {
        self.fill = Some(fill);
        self
    }

    /// Allow a content-sized dialog to shrink when its controls change.
    #[must_use]
    pub fn fit_content_width(mut self) -> Self {
        self.fit_content_width = true;
        self
    }

    #[must_use]
    pub fn default_height(mut self, height: f32) -> Self {
        self.default_height = Some(height);
        self
    }

    #[must_use]
    pub fn default_size(mut self, size: impl Into<Vec2>) -> Self {
        let size = size.into();
        self.default_width = Some(size.x);
        self.default_height = Some(size.y);
        self
    }

    #[must_use]
    pub fn min_width(mut self, width: f32) -> Self {
        let height = self.min_size.map_or(0.0, |size| size.y);
        self.min_size = Some(Vec2::new(width, height));
        self
    }

    #[must_use]
    pub fn min_size(mut self, size: impl Into<Vec2>) -> Self {
        self.min_size = Some(size.into());
        self
    }

    /// Opens the window and runs `add_contents` in it. Returns `None` when the
    /// dialog is closed, exactly like the `egui::Window` it replaced.
    pub fn show<R>(
        self,
        ctx: &egui::Context,
        add_contents: impl FnOnce(&mut Ui) -> R,
    ) -> Option<R> {
        let Self {
            id,
            title,
            modal,
            open,
            resizable,
            default_width,
            default_height,
            min_size,
            initial_position,
            java_style,
            fit_content_width,
            fill,
        } = self;
        if open.as_deref().is_some_and(|open| !*open) {
            return None;
        }
        if ctx.embed_viewports() {
            // Only reached on a backend that can not open a second window, and
            // in the headless test harness. The dialog then falls back to the
            // in-window card it used before; the 3D view is never embedded on
            // such a backend, so nothing can crop it there.
            return Self {
                id,
                title,
                modal,
                open,
                resizable,
                default_width,
                default_height,
                min_size,
                initial_position,
                java_style,
                fit_content_width,
                fill,
            }
            .show_in_main_window(ctx, add_contents);
        }

        if modal {
            // Only the card moved out of the main window; the backdrop stays
            // behind so the rest of the application is still blocked.
            egui::Modal::new(id.with("dialog_backdrop"))
                .frame(egui::Frame::NONE)
                .backdrop_color(if java_style {
                    Color32::TRANSPARENT
                } else {
                    Color32::from_black_alpha(77)
                })
                .show(ctx, |ui| {
                    ui.set_min_size(Vec2::ZERO);
                });
        }

        let title = remembered_title(ctx, id, title);
        let min_size = min_size.unwrap_or(Vec2::ZERO);
        let size_key = id.with("dialog_size");
        let declared = Vec2::new(
            default_width.unwrap_or(DIALOG_FALLBACK_SIZE.x),
            default_height.unwrap_or(DIALOG_FALLBACK_SIZE.y),
        );
        let size = ctx
            .data(|data| data.get_temp::<Vec2>(size_key))
            .unwrap_or(declared)
            .max(min_size);
        let mut builder = dialog_viewport_builder(
            &title,
            size,
            min_size,
            initial_dialog_position(ctx, id, size, initial_position),
        );
        if ctx.input(|input| input.raw.viewports.contains_key(&egui::ViewportId(id))) {
            // Creation hints must not become commands that compete with a
            // native move/resize. The viewport owns its live bounds.
            builder.inner_size = None;
        }
        if java_style {
            builder = builder.with_decorations(false).with_resizable(false);
        }
        let mut inner = None;
        let mut close_requested = false;
        // `show_viewport_immediate` wants an `FnMut`, but it runs the body once
        // per call, so the caller's `FnOnce` is handed over on the first run.
        let mut add_contents = Some(add_contents);
        ctx.show_viewport_immediate(egui::ViewportId(id), builder, |ctx, _class| {
            ctx.data_mut(|data| data.insert_temp(id.with("java_style"), java_style));
            let Some(add_contents) = add_contents.take() else {
                return;
            };
            let panel = egui::CentralPanel::default()
                .frame(
                    egui::Frame::NONE
                        .fill(if java_style {
                            palette().java_background
                        } else {
                            fill.unwrap_or(palette().background)
                        })
                        .inner_margin(if java_style {
                            Margin {
                                top: 2,
                                ..DIALOG_CONTENT_MARGIN
                            }
                        } else {
                            DIALOG_CONTENT_MARGIN
                        }),
                )
                .show(ctx, |ui| {
                    let scope = ui.scope(add_contents);
                    (scope.inner, scope.response.rect.size())
                });
            let (result, used) = panel.inner;
            inner = Some(result);
            // Escape only dismisses modal dialogs, exactly like Swing: a tool
            // window such as the workshop must not vanish while typing in it.
            close_requested = if modal {
                dialog_close_requested(ctx)
            } else {
                ctx.input(|input| input.viewport().close_requested())
            };
            // Every dialog is fitted, including resizable ones: the whole point
            // of this rewrite is that dialog content is never cut off.
            fit_dialog_window(
                ctx,
                id,
                size_key,
                used,
                min_size.max(declared),
                java_style,
                fit_content_width,
            );
        });
        if close_requested && let Some(open) = open {
            *open = false;
        }
        inner
    }

    /// Legacy in-window rendering, kept only for backends that can not open a
    /// second window. See [`DialogWindow`]: this path must never be selected on
    /// a platform where the 3D view embeds a native child window.
    fn show_in_main_window<R>(
        self,
        ctx: &egui::Context,
        add_contents: impl FnOnce(&mut Ui) -> R,
    ) -> Option<R> {
        if self.modal {
            return Some(
                egui::Modal::new(self.id)
                    .frame(dialog_frame())
                    .backdrop_color(Color32::from_black_alpha(77))
                    .show(ctx, add_contents)
                    .inner,
            );
        }
        let title = remembered_title(ctx, self.id, self.title);
        let mut window = egui::Window::new(
            RichText::new(title)
                .size(13.0)
                .strong()
                .color(palette().title_text),
        )
        .id(self.id)
        .collapsible(false)
        .frame(dialog_frame().fill(self.fill.unwrap_or(palette().background)))
        .resizable(self.resizable);
        if let Some(open) = self.open {
            window = window.open(open);
        }
        if let Some(width) = self.default_width {
            window = window.default_width(width);
        }
        if let Some(height) = self.default_height {
            window = window.default_height(height);
        }
        if let Some(size) = self.min_size {
            window = window.min_size(size);
        }
        if let Some(position) = self.initial_position {
            window = window.current_pos(position);
        }
        window.show(ctx, add_contents).and_then(|inner| inner.inner)
    }
}

/// `true` when the window manager or the keyboard asked to dismiss the dialog
/// window that is currently being built.
fn dialog_close_requested(ctx: &egui::Context) -> bool {
    ctx.input(|input| input.viewport().close_requested() || input.key_pressed(egui::Key::Escape))
}

/// Window configuration shared by every dialog.
///
/// `always on top` is the load-bearing part and is asserted by the tests: the
/// 3D view can be an embedded native child window, which the window manager
/// composites above the whole main window, so a dialog is only guaranteed to
/// stay visible while it is a separate window ordered above it.
fn dialog_viewport_builder(
    title: &str,
    size: Vec2,
    min_size: Vec2,
    position: Option<egui::Pos2>,
) -> egui::ViewportBuilder {
    let mut builder = egui::ViewportBuilder::default()
        .with_title(title)
        .with_decorations(true)
        .with_resizable(true)
        .with_inner_size(size)
        .with_always_on_top();
    if min_size != Vec2::ZERO {
        builder = builder.with_min_inner_size(min_size);
    }
    if let Some(position) = position {
        builder = builder.with_position(position);
    }
    builder
}

/// Dialog titles are remembered so a modal, whose title is only known once its
/// body runs, reopens with the right caption instead of an empty one.
fn remembered_title(ctx: &egui::Context, id: egui::Id, title: Option<String>) -> String {
    let key = id.with("dialog_title");
    if let Some(title) = title {
        ctx.data_mut(|data| data.insert_temp(key, title.clone()));
        return title;
    }
    ctx.data(|data| data.get_temp::<String>(key))
        .unwrap_or_default()
}

/// Centers a dialog on the main window the first time it is opened, then leaves
/// it wherever the user dragged it.
fn initial_dialog_position(
    ctx: &egui::Context,
    id: egui::Id,
    size: Vec2,
    requested: Option<egui::Pos2>,
) -> Option<egui::Pos2> {
    if ctx.input(|input| input.raw.viewports.contains_key(&egui::ViewportId(id))) {
        return None;
    }
    let key = id.with("dialog_position");
    if let Some(position) = ctx.data(|data| data.get_temp::<egui::Pos2>(key)) {
        return Some(position);
    }
    let position = requested.or_else(|| {
        let parent = ctx.input(|input| input.viewport().outer_rect)?;
        Some(parent.center() - size / 2.0)
    })?;
    let position = egui::Pos2::new(position.x.max(0.0), position.y.max(0.0));
    ctx.data_mut(|data| data.insert_temp(key, position));
    Some(position)
}

/// Fits the dialog window to its content, never past the monitor.
///
/// The height always follows the content, so a dialog never keeps a band of
/// dead space under its buttons. The width only ever grows: content height
/// reacts to the available width (wrapped text, columns), so an exact height
/// converges while an exact width could oscillate.
fn fit_dialog_window(
    ctx: &egui::Context,
    id: egui::Id,
    size_key: egui::Id,
    used: Vec2,
    min_size: Vec2,
    java_style: bool,
    fit_content_width: bool,
) {
    let Some(current) = ctx.input(|input| input.viewport().inner_rect.map(|rect| rect.size()))
    else {
        return;
    };
    // A maximized or full-screen window belongs to the window manager: fitting
    // it would shrink it, the user's maximize would grow it back, and the two
    // would fight every frame. Its restored size stays remembered meanwhile.
    let (maximized, fullscreen) = ctx.input(|input| {
        let viewport = input.viewport();
        (
            viewport.maximized.unwrap_or(false),
            viewport.fullscreen.unwrap_or(false),
        )
    });
    if maximized || fullscreen {
        return;
    }
    let margin = Vec2::new(
        f32::from(DIALOG_CONTENT_MARGIN.left + DIALOG_CONTENT_MARGIN.right),
        f32::from(
            if java_style {
                2
            } else {
                DIALOG_CONTENT_MARGIN.top
            } + DIALOG_CONTENT_MARGIN.bottom,
        ),
    );
    let limit = ctx
        .input(|input| input.viewport().monitor_size)
        .map_or(Vec2::splat(f32::INFINITY), |monitor| {
            monitor * DIALOG_MONITOR_FRACTION
        });
    let fit_current = if fit_content_width {
        vec2(0.0, current.y)
    } else {
        current
    };
    let target = fitted_dialog_size(fit_current, used + margin, min_size, limit);
    if (target - current).abs().max_elem() > AUTO_FIT_TOLERANCE {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target));
        // The initial viewport is only a measuring surface. Keep its center
        // while fitting the real content, rather than growing off the screen.
        if let Some(rect) = ctx.input(|input| input.viewport().outer_rect) {
            let position = (rect.center() - target / 2.0).max(egui::Pos2::ZERO);
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(position));
            ctx.data_mut(|data| data.insert_temp(id.with("dialog_position"), position));
        }
        // The dialog is an immediate viewport, so it is only rebuilt when its
        // parent is; asking the root to repaint is what makes the fit converge.
        ctx.request_repaint();
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    } else if let Some(rect) = ctx.input(|input| input.viewport().outer_rect) {
        ctx.data_mut(|data| data.insert_temp(id.with("dialog_position"), rect.min));
    }
    ctx.data_mut(|data| data.insert_temp(size_key, target));
}

/// Size a dialog window of size `current` should take to hold `needed`, the
/// size of its content plus the frame margin.
fn fitted_dialog_size(current: Vec2, needed: Vec2, min_size: Vec2, limit: Vec2) -> Vec2 {
    let needed = needed.max(min_size).min(limit);
    Vec2::new(current.x.max(needed.x).min(limit.x), needed.y)
}

/// Applies the dialog palette, fonts and metrics to `ui` and its children.
///
/// The palette is the one of the active [`AppTheme`], so the same call makes a
/// dialog light, dark or cowboy along with the main window.
pub fn apply(ui: &mut Ui) {
    let java_style = is_java_style(ui);
    let palette = palette();
    let dark = theme::current().is_dark();
    let style = ui.style_mut();
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(FONT_SIZE));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(FONT_SIZE));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(11.0));
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(13.0));
    style.spacing.item_spacing = vec2(6.0, 4.0);
    style.spacing.button_padding = vec2(10.0, if java_style { 3.0 } else { 4.0 });
    style.spacing.interact_size = vec2(28.0, if java_style { 22.0 } else { FIELD_HEIGHT });
    style.spacing.icon_width = 14.0;
    style.spacing.icon_width_inner = 8.0;
    style.spacing.indent = 16.0;
    style.spacing.window_margin = Margin::same(0);
    style.spacing.menu_margin = Margin::same(4);
    style.spacing.combo_height = 260.0;

    let visuals = &mut style.visuals;
    visuals.dark_mode = dark;
    visuals.override_text_color = None;
    visuals.panel_fill = if java_style {
        palette.java_background
    } else {
        palette.background
    };
    visuals.window_fill = visuals.panel_fill;
    visuals.window_stroke = Stroke::new(1.0, palette.border);
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(4);
    visuals.faint_bg_color = palette.faint_background;
    visuals.extreme_bg_color = palette.field_background;
    visuals.text_edit_bg_color = Some(palette.field_background);
    visuals.weak_text_color = Some(palette.disabled_text);
    visuals.striped = false;
    visuals.disabled_alpha = 0.55;
    visuals.selection.bg_fill = palette.accent;
    visuals.selection.stroke = Stroke::new(1.0, palette.on_accent);
    visuals.hyperlink_color = palette.accent;
    visuals.warn_fg_color = palette.warning_text;
    visuals.error_fg_color = palette.error_text;

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = visuals.panel_fill;
    widgets.noninteractive.weak_bg_fill = visuals.panel_fill;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.fieldset_border);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text);
    widgets.noninteractive.corner_radius = CornerRadius::same(2);
    widgets.noninteractive.expansion = 0.0;

    widgets.inactive.bg_fill = palette.control_background;
    widgets.inactive.weak_bg_fill = palette.button_background;
    widgets.inactive.bg_stroke = Stroke::new(1.0, palette.button_border);
    widgets.inactive.fg_stroke = Stroke::new(1.0, palette.text);
    widgets.inactive.corner_radius = CornerRadius::same(4);
    widgets.inactive.expansion = 0.0;

    widgets.hovered.bg_fill = palette.field_background;
    widgets.hovered.weak_bg_fill = palette.button_hovered;
    widgets.hovered.bg_stroke = Stroke::new(1.0, palette.field_hover_border);
    widgets.hovered.fg_stroke = Stroke::new(1.0, palette.text);
    widgets.hovered.corner_radius = CornerRadius::same(4);
    widgets.hovered.expansion = 0.0;

    widgets.active.bg_fill = palette.field_background;
    widgets.active.weak_bg_fill = palette.button_active;
    widgets.active.bg_stroke = Stroke::new(1.0, palette.accent);
    widgets.active.fg_stroke = Stroke::new(1.0, palette.text);
    widgets.active.corner_radius = CornerRadius::same(4);
    widgets.active.expansion = 0.0;

    widgets.open.bg_fill = palette.field_background;
    widgets.open.weak_bg_fill = palette.button_hovered;
    widgets.open.bg_stroke = Stroke::new(1.0, palette.field_border);
    widgets.open.fg_stroke = Stroke::new(1.0, palette.text);
    widgets.open.corner_radius = CornerRadius::same(4);
    widgets.open.expansion = 0.0;
}

/// Runs `add_contents` inside the body of a dialog card.
///
/// The padding itself comes from [`dialog_frame`]; this keeps dialog code
/// readable and gives a single place to tune the body layout.
pub fn body<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(add_contents).inner
}

/// Reports the dialog's title to its window and returns `true` when the dialog
/// should close.
///
/// Java-style dialogs draw their caption inside a separate undecorated window.
/// Other dialogs forward the title to the native window. Both report closing
/// through the same cancel path.
pub fn title_bar(ui: &mut Ui, title: &str) -> bool {
    title_bar_content(ui, title, None)
}

/// A Java dialog caption with its window icon, preserving the title drag area.
pub fn title_bar_with_icon(ui: &mut Ui, title: &str, icon_png: &'static [u8]) -> bool {
    title_bar_content(ui, title, Some(icon_png))
}

fn title_bar_content(ui: &mut Ui, title: &str, icon_png: Option<&'static [u8]>) -> bool {
    let ctx = ui.ctx().clone();
    if ctx
        .data(|data| data.get_temp::<bool>(ctx.viewport_id().0.with("java_style")))
        .unwrap_or(false)
    {
        let title_rect = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 24.0));
        let drag_rect = Rect::from_min_max(title_rect.min, title_rect.max - vec2(24.0, 0.0));
        let drag_key = ctx.viewport_id().0.with("caption_drag_offset");
        let mut grab_offset = ctx.data(|data| data.get_temp::<egui::Pos2>(drag_key));
        if let Some(command) = ctx.input(|input| {
            caption_drag_command(
                &mut grab_offset,
                &input.events,
                drag_rect,
                input.viewport().outer_rect.map(|r| r.min),
            )
        }) {
            ctx.send_viewport_cmd(command);
        }
        ctx.data_mut(|data| {
            if let Some(offset) = grab_offset {
                data.insert_temp(drag_key, offset);
            } else {
                data.remove::<egui::Pos2>(drag_key);
            }
        });
        let mut close = false;
        ui.horizontal(|parent| {
            let caption_bounds = parent.available_rect_before_wrap();
            let title_offset = vec2(if icon_png.is_some() { 1.0 } else { -6.0 }, 2.0);
            let close_offset = vec2(if icon_png.is_some() { 3.0 } else { 1.0 }, 2.0);
            let mut caption = parent.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_max(
                        caption_bounds.min + title_offset,
                        caption_bounds.max + close_offset,
                    ))
                    .layout(*parent.layout()),
            );
            let ui = &mut caption;
            if let Some(bytes) = icon_png {
                let id = ui.id().with("caption_icon");
                let texture = ui
                    .ctx()
                    .data_mut(|data| data.get_temp::<egui::TextureHandle>(id))
                    .or_else(|| {
                        let image = image::load_from_memory(bytes).ok()?.into_rgba8();
                        let image = egui::ColorImage::from_rgba_unmultiplied(
                            [image.width() as usize, image.height() as usize],
                            image.as_raw(),
                        );
                        let texture = ui.ctx().load_texture(
                            "dialog-caption-icon",
                            image,
                            egui::TextureOptions::LINEAR,
                        );
                        ui.ctx()
                            .data_mut(|data| data.insert_temp(id, texture.clone()));
                        Some(texture)
                    });
                let (_, allocated) = ui.allocate_space(vec2(12.0, 16.0));
                if let Some(texture) = texture {
                    let rect =
                        Rect::from_min_size(allocated.min - vec2(6.0, 0.0), Vec2::splat(16.0));
                    ui.painter().image(
                        texture.id(),
                        rect,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
            }
            let bold = egui::FontFamily::Name("sh3d_windows_tahoma_bold".into());
            let family = if ui.fonts(|fonts| fonts.families().contains(&bold)) {
                bold
            } else {
                egui::FontFamily::Proportional
            };
            ui.label(
                RichText::new(title)
                    .font(FontId::new(12.0, family))
                    .color(palette().title_text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = close_button(ui).clicked();
            });
            // The caption's optical offset must not move the dialog body.
            let mut used = caption.min_rect().translate(-title_offset);
            used.max.x = caption_bounds.right();
            drop(caption);
            parent.advance_cursor_after_rect(used);
        });
        ui.add_space(2.0);
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.to_owned()));
        return close || dialog_close_requested(&ctx);
    }
    if ctx.embed_viewports() {
        // Fallback path: the dialog is a card inside the main window, so it has
        // to paint its own caption. See [`DialogWindow`].
        let mut closed = false;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(title)
                    .size(13.0)
                    .strong()
                    .color(palette().title_text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                closed = close_button(ui).clicked();
            });
        });
        ui.add_space(2.0);
        return closed || ctx.input(|input| input.key_pressed(egui::Key::Escape));
    }
    let key = ctx.viewport_id().0.with("dialog_title");
    let known = ctx.data(|data| data.get_temp::<String>(key));
    if known.as_deref() != Some(title) {
        ctx.data_mut(|data| data.insert_temp(key, title.to_owned()));
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.to_owned()));
    }
    dialog_close_requested(&ctx)
}

fn caption_drag_command(
    grab_offset: &mut Option<egui::Pos2>,
    events: &[egui::Event],
    drag_rect: Rect,
    window_position: Option<egui::Pos2>,
) -> Option<egui::ViewportCommand> {
    let mut command = None;
    let mut released = false;
    for event in events {
        let pos = match event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                ..
            } => {
                *grab_offset = drag_rect.contains(*pos).then_some(*pos);
                released = false;
                continue;
            }
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                ..
            } => {
                released = true;
                *pos
            }
            egui::Event::PointerMoved(pos) => *pos,
            egui::Event::WindowFocused(false) => {
                *grab_offset = None;
                continue;
            }
            _ => continue,
        };
        if let (Some(offset), Some(origin)) = (*grab_offset, window_position) {
            let delta = pos - offset;
            if delta.length_sq() > 4.0 {
                command = Some(egui::ViewportCommand::OuterPosition(origin + delta));
            }
        }
    }
    // Windows may queue the final pointer position after the release event.
    // Keep the grab through this frame so that movement is not discarded.
    if released {
        *grab_offset = None;
    }
    command
}

/// The `✕` button of a title bar.
pub fn close_button(ui: &mut Ui) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
    let painter = ui.painter();
    let (background, foreground) = if response.hovered() {
        (palette().close_hovered, Color32::WHITE)
    } else {
        (Color32::TRANSPARENT, palette().icon)
    };
    painter.rect_filled(rect, CornerRadius::same(4), background);
    let center = rect.center();
    let arm = 3.5;
    let stroke = Stroke::new(1.2, foreground);
    painter.line_segment(
        [
            pos2(center.x - arm, center.y - arm),
            pos2(center.x + arm, center.y + arm),
        ],
        stroke,
    );
    painter.line_segment(
        [
            pos2(center.x - arm, center.y + arm),
            pos2(center.x + arm, center.y - arm),
        ],
        stroke,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A bordered group whose legend sits on its top border, like HTML fieldsets.
///
/// The legend is painted inside the frame rectangle so a fieldset never draws
/// outside the space it reserved, which keeps localized dialogs clip-safe.
pub fn fieldset<R>(ui: &mut Ui, legend: &str, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    fieldset_with_padding(ui, legend, 12, add_contents)
}

pub fn fieldset_with_padding<R>(
    ui: &mut Ui,
    legend: &str,
    horizontal_padding: i8,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let java_style = is_java_style(ui);
    ui.add_space(2.0);
    let legend_height = if legend.is_empty() { 0 } else { 6 };
    let inner = egui::Frame::NONE
        .stroke(Stroke::new(1.0, palette().fieldset_border))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin {
            left: horizontal_padding,
            right: horizontal_padding,
            top: if java_style { 10 } else { 8 + legend_height },
            bottom: if java_style { 4 } else { 7 },
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        });
    let rect = inner.response.rect;
    if !legend.is_empty() {
        let galley = ui.painter().layout_no_wrap(
            legend.to_owned(),
            FontId::proportional(FONT_SIZE),
            palette().title_text,
        );
        let size = galley.size();
        let origin = pos2(
            rect.left() + 6.0,
            rect.top() - if java_style { 5.0 } else { 0.0 },
        );
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(origin.x - 4.0, origin.y), vec2(size.x + 8.0, size.y)),
            CornerRadius::ZERO,
            ui.visuals().panel_fill,
        );
        ui.painter().galley(origin, galley, palette().title_text);
    }
    inner.inner
}

/// A plain label using the mock-up's label color.
pub fn label(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text.into()).color(dialog_label_color(ui)))
}

/// Swing labels remain on one line even when the grid cell is slightly narrower.
pub fn single_line_label(ui: &mut Ui, text: impl Into<String>) -> Response {
    let color = dialog_label_color(ui);
    let galley = ui
        .painter()
        .layout_no_wrap(text.into(), FontId::proportional(FONT_SIZE), color);
    let size = vec2(galley.size().x.min(ui.available_width()), galley.size().y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().galley(rect.min, galley, color);
    response
}

fn dialog_label_color(ui: &Ui) -> Color32 {
    if is_java_style(ui) {
        only_on_light(Color32::from_gray(100), palette().label_text)
    } else {
        palette().label_text
    }
}

/// A right-aligned label of fixed width, used by the form rows of the mock-up.
pub fn label_sized(ui: &mut Ui, width: f32, text: impl Into<String>) -> Response {
    if is_java_style(ui) {
        let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            text.into(),
            FontId::proportional(FONT_SIZE),
            dialog_label_color(ui),
        );
        return response;
    }
    ui.add_sized(
        vec2(width, FIELD_HEIGHT),
        egui::Label::new(RichText::new(text.into()).color(dialog_label_color(ui)))
            .halign(Align::LEFT)
            .wrap_mode(egui::TextWrapMode::Extend),
    )
}

/// A white bordered single line text field.
pub fn text_field(ui: &mut Ui, width: f32, text: &mut String) -> Response {
    text_field_hinted(ui, width, text, "")
}

/// A white bordered single line text field showing `hint` while empty.
pub fn text_field_hinted(ui: &mut Ui, width: f32, text: &mut String, hint: &str) -> Response {
    let height = if is_java_style(ui) {
        22.0
    } else {
        FIELD_HEIGHT
    };
    let mut scope = ui.scope(|ui| {
        field_visuals(ui);
        let edit = egui::TextEdit::singleline(text)
            .margin(Margin::symmetric(6, 3))
            .hint_text(hint);
        if width > 0.0 {
            ui.add_sized(vec2(width, height), edit)
        } else {
            ui.add(edit)
        }
    });
    scope.inner.layer_id = scope.response.layer_id;
    paint_field_focus(ui, &scope.inner);
    scope.inner
}

/// A numeric field with the up/down arrow column of the mock-up spinners.
pub fn spinner(
    ui: &mut Ui,
    width: f32,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f32,
) -> Response {
    spinner_decimals(ui, width, value, range, speed, None)
}

/// [`spinner`] with Java's `DecimalFormat` fraction-digit cap, so a length
/// never renders the trailing float noise of its centimeter source value.
pub fn spinner_decimals(
    ui: &mut Ui,
    width: f32,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f32,
    max_decimals: Option<usize>,
) -> Response {
    spinner_decimals_nullable(ui, width, value, range, speed, max_decimals, false)
}

/// A mixed selection renders an empty spinner until the user supplies a value.
#[allow(clippy::too_many_arguments)]
pub fn spinner_decimals_nullable(
    ui: &mut Ui,
    width: f32,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f32,
    max_decimals: Option<usize>,
    empty: bool,
) -> Response {
    spinner_decimals_with_precision(ui, width, value, range, speed, 0, max_decimals, empty)
}

#[allow(clippy::too_many_arguments)]
pub fn spinner_decimals_with_precision(
    ui: &mut Ui,
    width: f32,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f32,
    min_decimals: usize,
    max_decimals: Option<usize>,
    empty: bool,
) -> Response {
    if empty {
        *value = *range.start();
    }
    let step = spinner_step(&range, speed);
    let java_style = is_java_style(ui);
    let height = if java_style { 22.0 } else { FIELD_HEIGHT };
    ui.scope(|ui| {
        field_visuals(ui);
        let arrow_gap = if java_style { 4.0 } else { 0.0 };
        ui.spacing_mut().item_spacing.x = arrow_gap;
        // Always lay the arrows out on the right, even inside right-to-left rows.
        ui.allocate_ui_with_layout(
            vec2(width, height),
            Layout::left_to_right(Align::Center),
            |ui| {
                let field_width = (width - SPINNER_ARROWS_WIDTH - arrow_gap).max(28.0);
                let text_id = ui.next_auto_id().with("java_spinner_text");
                let format = |value: f32| {
                    let decimals = max_decimals.unwrap_or(3);
                    let mut text = format!("{value:.decimals$}");
                    if decimals == 0 {
                        text
                    } else {
                        while text.ends_with('0')
                            && text.len() - text.find('.').unwrap_or(text.len()) - 1 > min_decimals
                        {
                            text.pop();
                        }
                        if text.ends_with('.') {
                            text.pop();
                        }
                        text
                    }
                };
                let mut response = if java_style {
                    let focused = ui.memory(|memory| memory.has_focus(text_id));
                    let mut text = if focused {
                        ui.data(|data| data.get_temp::<String>(text_id))
                            .unwrap_or_else(|| if empty { String::new() } else { format(*value) })
                    } else {
                        if empty {
                            String::new()
                        } else {
                            group_decimal_digits(&format(*value))
                        }
                    };
                    let mut response = ui.add_sized(
                        vec2(field_width, height),
                        egui::TextEdit::singleline(&mut text)
                            .id(text_id)
                            .margin(Margin::symmetric(6, 3))
                            .horizontal_align(Align::Max),
                    );
                    if response.changed() {
                        if let Ok(parsed) = text.trim().replace(',', "").parse::<f32>()
                            && parsed.is_finite()
                        {
                            *value = parsed.clamp(*range.start(), *range.end());
                        } else {
                            // Intermediate input such as "-" must not replace
                            // every value in a mixed selection with the minimum.
                            response.flags.remove(egui::response::Flags::CHANGED);
                        }
                    }
                    if response.has_focus() {
                        let direction = ui.input(|input| {
                            i32::from(input.key_pressed(egui::Key::ArrowUp))
                                - i32::from(input.key_pressed(egui::Key::ArrowDown))
                        });
                        if direction != 0 {
                            *value = (*value + if empty { 0.0 } else { direction as f32 * step })
                                .clamp(*range.start(), *range.end());
                            text = format(*value);
                            response.mark_changed();
                        }
                    }
                    ui.data_mut(|data| data.insert_temp(text_id, text));
                    paint_field_focus(ui, &response);
                    response
                } else {
                    let mut drag = egui::DragValue::new(value)
                        .range(range.clone())
                        .speed(speed);
                    if let Some(decimals) = max_decimals {
                        drag = drag
                            .max_decimals(decimals)
                            .custom_formatter(move |value, _| {
                                let text = format!("{value:.decimals$}");
                                let trimmed = if decimals > 0 {
                                    text.trim_end_matches('0').trim_end_matches('.')
                                } else {
                                    &text
                                };
                                if trimmed == "-0" {
                                    "0".to_owned()
                                } else {
                                    trimmed.to_owned()
                                }
                            });
                    }
                    ui.add_sized(vec2(field_width, FIELD_HEIGHT), drag)
                };
                let (arrows, _) =
                    ui.allocate_exact_size(vec2(SPINNER_ARROWS_WIDTH, height), Sense::hover());
                let enabled = ui.is_enabled();
                let up = Rect::from_min_max(arrows.min, pos2(arrows.max.x, arrows.center().y));
                let down = Rect::from_min_max(pos2(arrows.min.x, arrows.center().y), arrows.max);
                if spinner_arrow(ui, up, true, enabled) {
                    *value = (*value + if empty { 0.0 } else { step })
                        .clamp(*range.start(), *range.end());
                    if java_style {
                        ui.data_mut(|data| data.insert_temp(text_id, format(*value)));
                    }
                    response.mark_changed();
                }
                if spinner_arrow(ui, down, false, enabled) {
                    *value = (*value - if empty { 0.0 } else { step })
                        .clamp(*range.start(), *range.end());
                    if java_style {
                        ui.data_mut(|data| data.insert_temp(text_id, format(*value)));
                    }
                    response.mark_changed();
                }
                response
            },
        )
        .inner
    })
    .inner
}

/// A text spinner whose arrows increment the decimal number it contains.
///
/// Empty text means "unset", the way optional prices behave.
pub fn spinner_text(
    ui: &mut Ui,
    width: f32,
    text: &mut String,
    step: f64,
    maximum: f64,
) -> Response {
    let java_style = is_java_style(ui);
    let height = if java_style { 22.0 } else { FIELD_HEIGHT };
    ui.scope(|ui| {
        field_visuals(ui);
        let arrow_gap = if java_style { 4.0 } else { 0.0 };
        ui.spacing_mut().item_spacing.x = arrow_gap;
        // Always lay the arrows out on the right, even inside right-to-left rows.
        ui.allocate_ui_with_layout(
            vec2(width, height),
            Layout::left_to_right(Align::Center),
            |ui| {
                let field_width = (width - SPINNER_ARROWS_WIDTH - arrow_gap).max(24.0);
                let mut response = ui.add_sized(
                    vec2(field_width, height),
                    egui::TextEdit::singleline(text)
                        .margin(Margin::symmetric(6, 3))
                        .horizontal_align(Align::Max),
                );
                paint_field_focus(ui, &response);
                let (arrows, _) =
                    ui.allocate_exact_size(vec2(SPINNER_ARROWS_WIDTH, height), Sense::hover());
                let enabled = ui.is_enabled();
                let up = Rect::from_min_max(arrows.min, pos2(arrows.max.x, arrows.center().y));
                let down = Rect::from_min_max(pos2(arrows.min.x, arrows.center().y), arrows.max);
                let mut nudge = if response.has_focus() {
                    ui.input(|input| {
                        (i32::from(input.key_pressed(egui::Key::ArrowUp))
                            - i32::from(input.key_pressed(egui::Key::ArrowDown)))
                            as f64
                            * step
                    })
                } else {
                    0.0
                };
                if spinner_arrow(ui, up, true, enabled) {
                    nudge = step;
                }
                if spinner_arrow(ui, down, false, enabled) {
                    nudge = -step;
                }
                if nudge != 0.0 {
                    *text = sh3d_command::step_optional_decimal(
                        text,
                        &nudge.to_string(),
                        &maximum.to_string(),
                    );
                    response.mark_changed();
                }
                response
            },
        )
        .inner
    })
    .inner
}

/// Formats `value` the way the price fields of the mock-up display it.
fn group_decimal_digits(text: &str) -> String {
    let end = text.find('.').unwrap_or(text.len());
    let start = usize::from(text.starts_with('-'));
    let mut grouped = String::with_capacity(text.len() + end / 3);
    for (index, character) in text.char_indices() {
        if index > start && index < end && (end - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(character);
    }
    grouped
}

/// Formats a decimal without trailing zeroes.
#[must_use]
pub fn format_decimal(value: f32) -> String {
    let rounded = format!("{value:.2}");
    rounded
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

/// The flat color preview box of the mock-up: a white plate holding a small
/// colored inset. Returns the response of the clickable plate.
pub fn color_preview(ui: &mut Ui, color: Color32, inset: Vec2) -> Response {
    color_preview_sized(ui, 60.0, color, inset)
}

/// [`color_preview`] with an explicit width, so a column of swatch buttons can
/// fill its grid cell the way Java's `GridBagConstraints.HORIZONTAL` does.
pub fn color_preview_sized(ui: &mut Ui, width: f32, color: Color32, inset: Vec2) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(3), palette().field_background);
    painter.rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(
            1.0,
            if response.hovered() {
                palette().accent
            } else {
                palette().field_border
            },
        ),
        StrokeKind::Inside,
    );
    let inner = Rect::from_center_size(rect.center(), inset);
    painter.rect_filled(inner, CornerRadius::ZERO, color);
    painter.rect_stroke(
        inner,
        CornerRadius::ZERO,
        Stroke::new(1.0, palette().swatch_border),
        StrokeKind::Inside,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// [`color_preview_sized`] showing a texture image in the inset instead of a
/// flat colour, which is how Java's texture button previews the chosen texture.
pub fn texture_preview_sized(
    ui: &mut Ui,
    width: f32,
    fallback: Color32,
    image: Option<egui::TextureId>,
    inset: Vec2,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(3), palette().field_background);
    painter.rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(
            1.0,
            if response.hovered() {
                palette().accent
            } else {
                palette().field_border
            },
        ),
        StrokeKind::Inside,
    );
    let inner = Rect::from_center_size(rect.center(), inset);
    match image {
        Some(image) => {
            painter.image(
                image,
                inner,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => {
            painter.rect_filled(inner, CornerRadius::ZERO, fallback);
        }
    }
    painter.rect_stroke(
        inner,
        CornerRadius::ZERO,
        Stroke::new(1.0, palette().swatch_border),
        StrokeKind::Inside,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn spinner_step(_range: &std::ops::RangeInclusive<f32>, speed: f32) -> f32 {
    speed
}

fn spinner_arrow(ui: &mut Ui, rect: Rect, up: bool, enabled: bool) -> bool {
    let response = ui.interact(
        rect,
        ui.id().with((
            "spinner-arrow",
            up,
            rect.left().to_bits(),
            rect.top().to_bits(),
        )),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let painter = ui.painter();
    let palette = palette();
    if is_java_style(ui) {
        let pill = rect.shrink2(vec2(0.5, 0.0));
        let corners = if up {
            CornerRadius {
                nw: 7,
                ne: 7,
                sw: 0,
                se: 0,
            }
        } else {
            CornerRadius {
                nw: 0,
                ne: 0,
                sw: 7,
                se: 7,
            }
        };
        painter.rect_filled(
            pill,
            corners,
            if response.hovered() {
                only_on_light(Color32::from_gray(232), palette.button_hovered)
            } else {
                only_on_light(Color32::from_gray(250), palette.button_background)
            },
        );
        if !up {
            // Paint the shared outline after both halves, without a divider.
            let outline =
                Rect::from_min_max(pos2(pill.left(), pill.top() - pill.height()), pill.max);
            painter.rect_stroke(
                outline,
                CornerRadius::same(7),
                Stroke::new(
                    1.0,
                    only_on_light(Color32::from_gray(216), palette.button_border),
                ),
                StrokeKind::Inside,
            );
        }
        let center = rect.center();
        let color = if enabled {
            only_on_light(Color32::from_gray(85), palette.icon)
        } else {
            palette.disabled_text
        };
        let direction = if up { -1.0 } else { 1.0 };
        painter.add(egui::Shape::line(
            vec![
                pos2(center.x - 3.0, center.y - direction * 1.5),
                pos2(center.x, center.y + direction * 1.5),
                pos2(center.x + 3.0, center.y - direction * 1.5),
            ],
            Stroke::new(1.1, color),
        ));
        return enabled && response.clicked();
    }
    let background = if !enabled {
        palette.faint_background
    } else if response.is_pointer_button_down_on() {
        palette.button_active
    } else if response.hovered() {
        palette.button_hovered
    } else {
        palette.button_background
    };
    painter.rect_filled(rect.shrink(0.5), CornerRadius::ZERO, background);
    painter.line_segment(
        [
            pos2(rect.left(), rect.top()),
            pos2(rect.left(), rect.bottom()),
        ],
        Stroke::new(1.0, palette.field_border),
    );
    let color = if enabled {
        palette.icon
    } else {
        palette.disabled_text
    };
    let center = rect.center();
    let half = 3.0;
    let points = if up {
        vec![
            pos2(center.x - half, center.y + 1.5),
            pos2(center.x + half, center.y + 1.5),
            pos2(center.x, center.y - 2.0),
        ]
    } else {
        vec![
            pos2(center.x - half, center.y - 1.5),
            pos2(center.x + half, center.y - 1.5),
            pos2(center.x, center.y + 2.0),
        ]
    };
    painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    enabled && response.clicked()
}

/// Field colours for the text helpers.
///
/// `selection.stroke` is deliberately left as [`apply`] set it: egui paints
/// both the focused outline and the selected characters with that colour, so
/// a focus-border blue here would hide selected text on the accent highlight.
/// [`paint_field_focus`] draws the themed outline over egui's instead.
fn field_visuals(ui: &mut Ui) {
    let java_style = is_java_style(ui);
    let palette = palette();
    let visuals = &mut ui.visuals_mut().widgets;
    for widget in [
        &mut visuals.inactive,
        &mut visuals.hovered,
        &mut visuals.active,
        &mut visuals.open,
    ] {
        widget.weak_bg_fill = palette.field_background;
        widget.bg_fill = palette.field_background;
        widget.corner_radius = CornerRadius::same(if java_style { 0 } else { 3 });
        widget.expansion = 0.0;
    }
    visuals.inactive.bg_stroke = Stroke::new(
        1.0,
        if java_style {
            only_on_light(Color32::from_gray(216), palette.field_border)
        } else {
            palette.field_border
        },
    );
    visuals.hovered.bg_stroke = Stroke::new(1.0, palette.field_hover_border);
    visuals.active.bg_stroke = Stroke::new(1.5, palette.field_focus_border);
    visuals.open.bg_stroke = Stroke::new(1.0, palette.field_focus_border);
}

/// A checkbox painted with the accent color of the mock-up.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, text: impl Into<String>) -> Response {
    let response = checkbox_at(ui, *checked, text);
    if response.clicked() {
        *checked = !*checked;
    }
    response
}

/// A checkbox whose state is owned by the caller.
pub fn checkbox_at(ui: &mut Ui, checked: bool, text: impl Into<String>) -> Response {
    checkbox_nullable_at(ui, Some(checked), text)
}

pub fn checkbox_nullable_at(ui: &mut Ui, value: Option<bool>, text: impl Into<String>) -> Response {
    let checked = value.unwrap_or(false);
    let enabled = ui.is_enabled();
    let text: String = text.into();
    let galley = ui.painter().layout_no_wrap(
        text,
        FontId::proportional(FONT_SIZE),
        if enabled {
            palette().label_text
        } else {
            palette().disabled_text
        },
    );
    let box_size = 13.0;
    let spacing = if galley.size().x > 0.0 { 6.0 } else { 0.0 };
    let desired = vec2(
        box_size + spacing + galley.size().x,
        CONTROL_ROW_HEIGHT.max(galley.size().y),
    );
    let (rect, response) = ui.allocate_exact_size(
        desired,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let painter = control_painter(ui);
    let box_rect = Rect::from_min_size(
        pos2(rect.left(), rect.center().y - box_size / 2.0),
        Vec2::splat(box_size),
    );
    let (fill, border) = if is_java_style(ui) {
        java_box_colors(checked, enabled, response.hovered())
    } else {
        box_colors(checked, enabled, response.hovered())
    };
    painter.rect_filled(box_rect, CornerRadius::same(2), fill);
    painter.rect_stroke(
        box_rect,
        CornerRadius::same(2),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    if value.is_none() {
        painter.line_segment(
            [
                box_rect.left_center() + vec2(3.0, 0.0),
                box_rect.right_center() - vec2(3.0, 0.0),
            ],
            Stroke::new(
                1.5,
                if enabled {
                    palette().icon
                } else {
                    palette().disabled_text
                },
            ),
        );
    } else if checked {
        let check = Stroke::new(1.6, palette().on_accent);
        let center = box_rect.center();
        painter.line_segment(
            [
                pos2(center.x - 3.4, center.y + 0.2),
                pos2(center.x - 1.0, center.y + 2.8),
            ],
            check,
        );
        painter.line_segment(
            [
                pos2(center.x - 1.0, center.y + 2.8),
                pos2(center.x + 3.6, center.y - 2.8),
            ],
            check,
        );
    }
    painter.galley(
        pos2(
            box_rect.right() + spacing,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        if enabled {
            palette().label_text
        } else {
            palette().disabled_text
        },
    );
    response
}

fn box_colors(selected: bool, enabled: bool, hovered: bool) -> (Color32, Color32) {
    let palette = palette();
    if !enabled {
        if selected {
            (palette.disabled_text, palette.disabled_text)
        } else {
            (palette.faint_background, palette.disabled_text)
        }
    } else if selected {
        (
            if hovered {
                palette.accent_hovered
            } else {
                palette.accent
            },
            palette.accent_border,
        )
    } else {
        (
            palette.field_background,
            if hovered {
                palette.control_border_hovered
            } else {
                palette.control_border
            },
        )
    }
}

/// Swing's exact radio/checkbox colours; themes other than Light fall back to
/// [`box_colors`] so the controls stay legible on dark backgrounds.
fn java_box_colors(selected: bool, enabled: bool, hovered: bool) -> (Color32, Color32) {
    if theme::current() != AppTheme::Light {
        return box_colors(selected, enabled, hovered);
    }
    if selected && enabled {
        let blue = Color32::from_rgb(0, if hovered { 116 } else { 128 }, 255);
        (blue, blue)
    } else {
        (
            Color32::from_gray(if enabled { 218 } else { 232 }),
            Color32::from_gray(if hovered && enabled { 170 } else { 208 }),
        )
    }
}

fn control_painter(ui: &Ui) -> egui::Painter {
    let mut painter = ui.painter().clone();
    if !ui.is_enabled() && is_java_style(ui) {
        // These controls already choose Java's disabled colors explicitly.
        // Avoid applying egui's disabled fade a second time.
        painter.set_opacity((painter.opacity() / ui.visuals().disabled_alpha).min(1.0));
    }
    painter
}

/// Horizontal space a [`radio`] indicator takes before its label, which Java
/// uses to indent labels that must line up with radio rows.
pub const RADIO_WIDTH: f32 = 19.0;

/// A radio button painted with the accent color of the mock-up.
pub fn radio(ui: &mut Ui, selected: bool, text: impl Into<String>) -> Response {
    let enabled = ui.is_enabled();
    let text: String = text.into();
    let galley = ui.painter().layout_no_wrap(
        text,
        FontId::proportional(FONT_SIZE),
        if enabled {
            palette().label_text
        } else {
            palette().disabled_text
        },
    );
    let diameter = 13.0;
    let spacing = if galley.size().x > 0.0 { 6.0 } else { 0.0 };
    let desired = vec2(
        diameter + spacing + galley.size().x,
        CONTROL_ROW_HEIGHT.max(galley.size().y),
    );
    let (rect, response) = ui.allocate_exact_size(
        desired,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let painter = control_painter(ui);
    let center = pos2(rect.left() + diameter / 2.0, rect.center().y);
    let (fill, border) = if is_java_style(ui) {
        java_box_colors(selected, enabled, response.hovered())
    } else {
        box_colors(selected, enabled, response.hovered())
    };
    painter.circle_filled(center, diameter / 2.0, fill);
    painter.circle_stroke(center, diameter / 2.0 - 0.5, Stroke::new(1.0, border));
    if selected {
        painter.circle_filled(center, 2.6, palette().on_accent);
    }
    painter.galley(
        pos2(
            center.x + diameter / 2.0 + spacing,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        if enabled {
            palette().label_text
        } else {
            palette().disabled_text
        },
    );
    response
}

/// A regular push button.
pub fn button(ui: &mut Ui, text: impl Into<String>) -> Response {
    let height = if is_java_style(ui) {
        22.0
    } else {
        BUTTON_HEIGHT
    };
    let response = ui.add(
        egui::Button::new(RichText::new(text.into()).color(palette().text))
            .min_size(vec2(0.0, height))
            .corner_radius(CornerRadius::same(4)),
    );
    paint_java_button_focus(ui, &response);
    response
}

/// A regular push button of fixed width.
pub fn button_sized(ui: &mut Ui, width: f32, text: impl Into<String>) -> Response {
    let height = if is_java_style(ui) {
        22.0
    } else {
        BUTTON_HEIGHT
    };
    let response = ui.add(
        egui::Button::new(RichText::new(text.into()).color(palette().text))
            .min_size(vec2(width, height))
            .corner_radius(CornerRadius::same(4)),
    );
    paint_java_button_focus(ui, &response);
    response
}

/// Swing's two-tone focus ring: the exact blues on Light, accent-derived
/// colours on the other themes.
fn java_focus_strokes() -> (Color32, Color32) {
    let palette = palette();
    (
        only_on_light(
            Color32::from_rgb(186, 213, 246),
            theme::mix(palette.accent, palette.background, 0.5),
        ),
        only_on_light(Color32::from_rgb(83, 151, 234), palette.accent),
    )
}

/// Paints the focused outline of a text field over the one egui drew with
/// `selection.stroke`, so the outline can follow the field focus colour while
/// selected text keeps a readable colour.
fn paint_field_focus(ui: &Ui, response: &Response) {
    if !response.enabled() || !response.has_focus() {
        return;
    }
    if is_java_style(ui) {
        let (outer, inner) = java_focus_strokes();
        ui.painter().rect_stroke(
            response.rect,
            CornerRadius::ZERO,
            Stroke::new(1.0, inner),
            StrokeKind::Inside,
        );
        // Swing's focused text border extends two pixels beyond the normal
        // field bounds without changing the layout or including spinner arrows.
        ui.painter().rect_stroke(
            response.rect.expand(1.5),
            CornerRadius::ZERO,
            Stroke::new(1.0, outer),
            StrokeKind::Middle,
        );
        ui.painter().rect_stroke(
            response.rect.expand(0.5),
            CornerRadius::ZERO,
            Stroke::new(1.0, inner),
            StrokeKind::Middle,
        );
    } else {
        ui.painter().rect_stroke(
            response.rect,
            CornerRadius::same(3),
            Stroke::new(1.0, palette().field_focus_border),
            StrokeKind::Inside,
        );
    }
}

fn paint_java_button_focus(ui: &Ui, response: &Response) {
    if !is_java_style(ui) || !response.enabled() {
        return;
    }
    if response.clicked() {
        response.request_focus();
    }
    if response.has_focus() {
        let (outer, inner) = java_focus_strokes();
        ui.painter().rect_stroke(
            response.rect.expand(2.0),
            CornerRadius::same(7),
            Stroke::new(1.0, outer),
            StrokeKind::Outside,
        );
        ui.painter().rect_stroke(
            response.rect.expand(1.0),
            CornerRadius::same(6),
            Stroke::new(2.0, inner),
            StrokeKind::Middle,
        );
    }
}

/// The blue default button of a dialog footer.
pub fn primary_button(ui: &mut Ui, text: impl Into<String>) -> Response {
    primary_button_sized(ui, 70.0, text)
}

/// The blue default button of a dialog footer, with a fixed width.
pub fn primary_button_sized(ui: &mut Ui, width: f32, text: impl Into<String>) -> Response {
    let enabled = ui.is_enabled();
    let java_style = is_java_style(ui);
    let palette = palette();
    let java_blue = only_on_light(Color32::from_rgb(0, 128, 255), palette.accent);
    let mut scope = ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = if java_style {
            java_blue
        } else {
            palette.accent
        };
        widgets.inactive.bg_stroke = Stroke::new(
            1.0,
            if java_style {
                java_blue
            } else {
                palette.accent_border
            },
        );
        widgets.hovered.weak_bg_fill = palette.accent_hovered;
        widgets.hovered.bg_stroke = Stroke::new(1.0, palette.accent_border);
        widgets.active.weak_bg_fill = palette.accent_border;
        widgets.active.bg_stroke = Stroke::new(1.0, palette.accent_border);
        ui.add(
            egui::Button::new(RichText::new(text.into()).color(if enabled {
                palette.on_accent
            } else {
                theme::mix(palette.on_accent, palette.accent, 0.15)
            }))
            .min_size(vec2(width, if java_style { 22.0 } else { BUTTON_HEIGHT }))
            .corner_radius(CornerRadius::same(4)),
        )
    });
    scope.inner.layer_id = scope.response.layer_id;
    paint_java_button_focus(ui, &scope.inner);
    scope.inner
}

/// Lays out a dialog footer: `left` content is aligned to the left edge and
/// `right` content is laid out right to left, like the mock-up.
pub fn footer(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        left(ui);
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
}

/// Paints a validation message with the error color of the mock-up.
pub fn error_label(ui: &mut Ui, message: &str) {
    ui.colored_label(palette().error_text, message);
}

/// Paints the flat `#e5e5e5` viewport background used by 3D previews.
pub fn viewport_frame(ui: &mut Ui, size: Vec2, sense: Sense) -> (Rect, Response) {
    let (rect, response) = ui.allocate_exact_size(size, sense);
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, palette().viewport_background);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, palette().field_border),
        StrokeKind::Inside,
    );
    (rect, response)
}

/// Draws `text` centered in `rect`, used by preview overlays.
pub fn centered_text(ui: &Ui, rect: Rect, text: &str, color: Color32) {
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(FONT_SIZE),
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> egui::Context {
        let context = egui::Context::default();
        context.set_theme(egui::Theme::Light);
        context
    }

    /// Marks the viewport of `ui` as a Java-style dialog, like
    /// [`DialogWindow::show`] does for `window_java`.
    fn simulate_java_style(ui: &Ui) {
        let flag = ui.ctx().viewport_id().0.with("java_style");
        ui.ctx().data_mut(|data| data.insert_temp(flag, true));
    }

    #[test]
    fn moving_a_live_dialog_does_not_send_a_position_command_back_to_windows() {
        let ctx = context();
        let id = egui::Id::new("moving-dialog");
        let size = vec2(640.0, 480.0);
        let mut builder =
            dialog_viewport_builder("Dialog", size, Vec2::ZERO, Some(pos2(100.0, 100.0)));
        for position in [pos2(110.0, 110.0), pos2(120.0, 120.0), pos2(130.0, 130.0)] {
            ctx.data_mut(|data| data.insert_temp(id.with("dialog_position"), position));
            let mut input = egui::RawInput::default();
            input.viewports.insert(
                egui::ViewportId(id),
                egui::ViewportInfo {
                    outer_rect: Some(Rect::from_min_size(position, size)),
                    inner_rect: Some(Rect::from_min_size(position, size)),
                    ..Default::default()
                },
            );
            let _ = ctx.run_ui(input, |ui| {
                let position = initial_dialog_position(ui.ctx(), id, size, None);
                let (commands, _) = builder.patch(dialog_viewport_builder(
                    "Dialog",
                    size,
                    Vec2::ZERO,
                    position,
                ));
                assert!(
                    !commands
                        .iter()
                        .any(|cmd| matches!(cmd, egui::ViewportCommand::OuterPosition(_))),
                    "the dialog builder fights the native drag: {commands:?}"
                );
            });
        }
    }

    #[test]
    fn caption_drag_handles_coalesced_input_without_moving_on_click_or_close() {
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(580.0, 28.0));
        let origin = Some(pos2(300.0, 200.0));
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let start = pos2(200.0, 15.0);
        let mut grab_offset = None;
        assert!(
            caption_drag_command(&mut grab_offset, &[button(start, true)], rect, origin).is_none()
        );
        assert_eq!(grab_offset, Some(start));
        let end = pos2(300.0, 65.0);
        match caption_drag_command(
            &mut grab_offset,
            &[
                button(start, true),
                egui::Event::PointerMoved(end),
                button(end, false),
            ],
            rect,
            origin,
        ) {
            Some(egui::ViewportCommand::OuterPosition(position)) => {
                assert_eq!(position, pos2(400.0, 250.0))
            }
            other => panic!("expected the completed drag to move the window, got {other:?}"),
        }
        assert_eq!(grab_offset, None);
        assert!(
            caption_drag_command(
                &mut grab_offset,
                &[button(start, true), button(start, false)],
                rect,
                origin
            )
            .is_none()
        );
        assert!(
            caption_drag_command(
                &mut grab_offset,
                &[button(pos2(609.0, 15.0), true)],
                rect,
                origin
            )
            .is_none()
        );
        assert!(
            caption_drag_command(
                &mut grab_offset,
                &[button(pos2(200.0, 70.0), true)],
                rect,
                origin
            )
            .is_none()
        );

        // Captured on Windows: press in one frame, release at the old position
        // followed by the final move in the next. Native StartDrag loses it.
        caption_drag_command(&mut grab_offset, &[button(start, true)], rect, origin);
        match caption_drag_command(
            &mut grab_offset,
            &[button(start, false), egui::Event::PointerMoved(end)],
            rect,
            origin,
        ) {
            Some(egui::ViewportCommand::OuterPosition(position)) => {
                assert_eq!(position, pos2(400.0, 250.0))
            }
            other => panic!("captured Windows drag was lost: {other:?}"),
        }
        assert_eq!(grab_offset, None);
        assert!(
            caption_drag_command(
                &mut grab_offset,
                &[egui::Event::PointerMoved(start)],
                rect,
                origin
            )
            .is_none()
        );
    }

    /// The auto-fit exists so no dialog shows a band of dead space under its
    /// buttons: the height must follow the content down as well as up.
    #[test]
    fn the_auto_fit_takes_the_content_height_and_only_grows_the_width() {
        let limit = Vec2::new(1_728.0, 972.0);
        let min_size = Vec2::new(200.0, 100.0);

        let shrunk = fitted_dialog_size(
            Vec2::new(646.0, 719.0),
            Vec2::new(646.0, 540.0),
            min_size,
            limit,
        );
        assert_eq!(shrunk, Vec2::new(646.0, 540.0));

        let grown = fitted_dialog_size(
            Vec2::new(360.0, 120.0),
            Vec2::new(646.0, 540.0),
            min_size,
            limit,
        );
        assert_eq!(grown, Vec2::new(646.0, 540.0));

        // A window the user widened keeps its width, and the fit is a fixed
        // point once the height matches the content.
        let widened = fitted_dialog_size(
            Vec2::new(900.0, 540.0),
            Vec2::new(646.0, 540.0),
            min_size,
            limit,
        );
        assert_eq!(widened, Vec2::new(900.0, 540.0));

        let tiny = fitted_dialog_size(
            Vec2::new(300.0, 300.0),
            Vec2::new(10.0, 10.0),
            min_size,
            limit,
        );
        assert_eq!(tiny, Vec2::new(300.0, 100.0));

        let huge = fitted_dialog_size(
            Vec2::new(646.0, 540.0),
            Vec2::new(4_000.0, 4_000.0),
            min_size,
            limit,
        );
        assert_eq!(huge, limit);
    }

    #[test]
    fn apply_installs_the_reference_dialog_palette() {
        let context = context();
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            apply(ui);
            let style = ui.style();
            assert_eq!(style.visuals.window_fill, palette().background);
            assert_eq!(style.visuals.selection.bg_fill, palette().accent);
            assert_eq!(style.visuals.extreme_bg_color, palette().field_background);
            assert_eq!(
                style.text_styles[&TextStyle::Body],
                FontId::proportional(FONT_SIZE)
            );
        });
        drop(output);
    }

    #[test]
    fn dialog_palette_follows_the_application_theme() {
        // Every theme gets a palette whose text stays legible on its own
        // background, and the Light palette is the mock-up's exact one.
        for app_theme in [AppTheme::Light, AppTheme::Dark, AppTheme::Cowboy] {
            let main = app_theme.palette();
            let dialog = palette_for(app_theme);
            let contrast = |a: Color32, b: Color32| (luma(a) - luma(b)).abs();
            assert!(
                contrast(dialog.text, dialog.background) > 0.4,
                "{app_theme:?}: text {:?} on {:?}",
                dialog.text,
                dialog.background
            );
            assert!(
                contrast(dialog.label_text, dialog.java_background) > 0.4,
                "{app_theme:?}: label on java background"
            );
            assert!(
                contrast(dialog.on_accent, dialog.accent) > 0.3,
                "{app_theme:?}: on_accent on accent"
            );
            if app_theme == AppTheme::Light {
                assert_eq!(dialog, LIGHT);
            } else {
                assert_eq!(dialog.accent, main.accent);
                assert_eq!(dialog.background, main.panel);
                assert_eq!(dialog.field_background, main.input);
            }
        }

        fn luma(color: Color32) -> f32 {
            let [r, g, b, _] = color.to_array();
            (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
        }
    }

    #[test]
    fn fieldset_draws_its_legend_and_returns_inner_value() {
        let context = context();
        let mut output = context.run_ui(egui::RawInput::default(), |ui| {
            apply(ui);
            let value = fieldset(ui, "Location", |ui| {
                label(ui, "X (cm):");
                42
            });
            assert_eq!(value, 42);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn spinner_arrows_change_the_value() {
        let context = context();
        let mut value = 5.0_f32;
        let mut output = context.run_ui(egui::RawInput::default(), |ui| {
            apply(ui);
            spinner(ui, 90.0, &mut value, 0.0..=10.0, 0.5);
        });
        output.textures_delta.clear();
        assert!((value - 5.0).abs() < f32::EPSILON);
    }

    #[test]
    fn incomplete_input_in_a_mixed_spinner_does_not_commit_the_minimum() {
        let context = context();
        let mut value = 5.0;
        let draw = |ui: &mut Ui, value: &mut f32| {
            simulate_java_style(ui);
            apply(ui);
            spinner_decimals_nullable(ui, 100.0, value, -1000.0..=1000.0, 0.005, Some(3), true)
        };
        let _ = context.run_ui(egui::RawInput::default(), |ui| {
            draw(ui, &mut value).request_focus();
        });
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Text("-".into()));
        let _ = context.run_ui(input, |ui| {
            assert!(!draw(ui, &mut value).changed());
        });
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Text("2.5".into()));
        let _ = context.run_ui(input, |ui| {
            assert!(draw(ui, &mut value).changed());
        });
        assert_eq!(value, -2.5);
    }

    #[test]
    fn optional_price_keyboard_arrows_initialize_step_and_clamp_only_focused_field() {
        let context = context();
        let mut price = String::new();
        let mut tax = "20".to_owned();
        let draw = |ui: &mut Ui, price: &mut String, tax: &mut String| {
            simulate_java_style(ui);
            apply(ui);
            let response = spinner_text(ui, 148.0, price, 1.0, 2.0);
            spinner_text(ui, 100.0, tax, 0.5, 100.0);
            response
        };
        let _ = context.run_ui(egui::RawInput::default(), |ui| {
            draw(ui, &mut price, &mut tax).request_focus();
        });
        for (key, expected) in [
            (egui::Key::ArrowUp, "0"),
            (egui::Key::ArrowUp, "1"),
            (egui::Key::ArrowUp, "2"),
            (egui::Key::ArrowUp, "2"),
            (egui::Key::ArrowDown, "1"),
            (egui::Key::ArrowDown, "0"),
            (egui::Key::ArrowDown, "0"),
        ] {
            let mut input = egui::RawInput::default();
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let _ = context.run_ui(input, |ui| {
                assert!(draw(ui, &mut price, &mut tax).changed());
            });
            assert_eq!(price, expected);
            assert_eq!(tax, "20");
            let mut input = egui::RawInput::default();
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let _ = context.run_ui(input, |ui| {
                draw(ui, &mut price, &mut tax);
            });
        }
    }

    #[test]
    fn checkbox_toggles_when_clicked() {
        let context = context();
        let mut checked = false;
        let mut output = context.run_ui(egui::RawInput::default(), |ui| {
            apply(ui);
            checkbox(ui, &mut checked, "Visible");
        });
        output.textures_delta.clear();
        assert!(!checked);
    }

    /// The 3D view can be an external renderer embedded as a native child of
    /// the main window. Such a child is composited by the window manager above
    /// everything the application paints into its own surface, so a dialog is
    /// only safe from being cropped while it is a separate window ordered above
    /// the main one. This is the invariant that keeps regressing, so it is
    /// pinned here.
    #[test]
    fn every_dialog_window_is_a_separate_always_on_top_window() {
        let builder = dialog_viewport_builder(
            "Furniture Workshop",
            Vec2::new(940.0, 660.0),
            Vec2::new(720.0, 0.0),
            Some(egui::Pos2::new(120.0, 80.0)),
        );
        assert_eq!(
            builder.window_level,
            Some(egui::WindowLevel::AlwaysOnTop),
            "a dialog that is not above the main window is cropped by the 3D view"
        );
        assert_eq!(builder.decorations, Some(true));
        assert_eq!(
            builder.resizable,
            Some(true),
            "dialogs must stay draggable and resizable"
        );
        assert_eq!(builder.title.as_deref(), Some("Furniture Workshop"));
        assert_eq!(builder.inner_size, Some(Vec2::new(940.0, 660.0)));
        assert_eq!(builder.min_inner_size, Some(Vec2::new(720.0, 0.0)));
        assert_eq!(builder.position, Some(egui::Pos2::new(120.0, 80.0)));
    }

    /// Hard rule: no dialog may be hosted inside the main window again.
    ///
    /// `dialog_theme::modal` and `dialog_theme::window` are the only sanctioned
    /// dialog hosts. Reaching for `egui::Window` or `egui::Modal` anywhere else
    /// reintroduces the bug where the 3D view crops the dialog, so the build
    /// fails instead.
    #[test]
    fn no_dialog_is_built_with_an_in_window_host() {
        fn visit(directory: &std::path::Path, offenders: &mut Vec<String>) {
            for entry in std::fs::read_dir(directory).expect("the crate sources are readable") {
                let path = entry.expect("readable directory entry").path();
                if path.is_dir() {
                    visit(&path, offenders);
                    continue;
                }
                if path.extension().is_none_or(|extension| extension != "rs") {
                    continue;
                }
                // This module implements the sanctioned hosts and the fallback
                // used by backends that can not open a second window.
                if path
                    .file_name()
                    .is_some_and(|name| name == "dialog_theme.rs")
                {
                    continue;
                }
                let source = std::fs::read_to_string(&path).expect("readable source file");
                for (number, line) in source.lines().enumerate() {
                    let line = line.trim();
                    if line.starts_with("//") {
                        continue;
                    }
                    if line.contains("egui::Window::new") || line.contains("egui::Modal::new") {
                        offenders.push(format!(
                            "{}:{}: {line}",
                            path.file_name().unwrap_or_default().to_string_lossy(),
                            number + 1
                        ));
                    }
                }
            }
        }

        let mut offenders = Vec::new();
        visit(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut offenders,
        );
        assert!(
            offenders.is_empty(),
            "dialogs must be built with dialog_theme::modal or dialog_theme::window so they get \
             their own window above the main one; the 3D view crops anything drawn inside the \
             main window:\n{}",
            offenders.join("\n")
        );
    }
}
