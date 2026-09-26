//! Bounded image preparation for the desktop background-image wizard.
//!
//! The Swing implementation first copies the chosen image to temporary
//! content, asks whether images larger than ten million pixels should be
//! reduced, and keeps the accepted bytes alive until the home is saved.  This
//! module owns the same lifetime boundary without coupling it to egui.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, Color32, Layout, Pos2, Rect, Sense, Stroke, Vec2};
use image::codecs::{jpeg::JpegEncoder, png::PngEncoder};
use image::imageops::FilterType;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageReader, Limits};
use sh3d_command::{
    BackgroundImageControllerError, BackgroundImageLoadDecision, BackgroundImageRotation,
    BackgroundImageWizardController, BackgroundImageWizardStep, ImagePixelDimensions,
    LargeBackgroundImageChoice, LoadedBackgroundImage, background_image_load_decision,
};
use sh3d_i18n::FormatArg;

use crate::dialog_theme as theme;
use crate::plan_dialog_localization::{
    BACKGROUND_IMAGE_CONTROLLER, BACKGROUND_IMAGE_PANEL, PlanDialogLocalization, WIZARD_PANE,
};
use sh3d_content::ContentRef;
use sh3d_core::{BackgroundImage, ContentProperty, Home};
use sh3d_render::{
    ImageInterpolation, JAVA_BACKGROUND_IMAGE_OPACITY, ModelRect, ResolvedPlanBackgroundImage,
    selected_background_image,
};
use sh3d_undo::ContextUndoHistory;
use tempfile::{Builder, NamedTempFile};
use thiserror::Error;

pub const MAX_BACKGROUND_IMAGE_ENCODED_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_BACKGROUND_IMAGE_DIMENSION: u32 = 32_768;
pub const MAX_BACKGROUND_IMAGE_DECODED_BYTES: u64 = 512 * 1024 * 1024;
pub const JAVA_SCALE_HANDLE_HIT_TOLERANCE_PX: f32 = 3.0;
pub const JAVA_MIN_SCALE_HANDLE_DISTANCE_PX: f32 = 2.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundPreviewImage {
    pub content_key: String,
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
}

impl BackgroundPreviewImage {
    #[must_use]
    pub const fn dimensions(&self) -> ImagePixelDimensions {
        ImagePixelDimensions {
            width: self.width,
            height: self.height,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackgroundPreviewTransform {
    pub translation: [f32; 2],
    pub image_scale: f32,
    pub image_dimensions: ImagePixelDimensions,
}

impl BackgroundPreviewTransform {
    #[must_use]
    pub fn fit(component_width: f32, component_height: f32, image: ImagePixelDimensions) -> Self {
        let image_scale = (component_width / image.width as f32)
            .min(component_height / image.height as f32)
            .max(f32::MIN_POSITIVE);
        let displayed_width = image.width as f32 * image_scale;
        let displayed_height = image.height as f32 * image_scale;
        Self {
            translation: [
                (component_width - displayed_width) / 2.0,
                (component_height - displayed_height) / 2.0,
            ],
            image_scale,
            image_dimensions: image,
        }
    }

    #[must_use]
    pub fn image_to_screen(self, point: [f32; 2]) -> [f32; 2] {
        [
            self.translation[0] + point[0] * self.image_scale,
            self.translation[1] + point[1] * self.image_scale,
        ]
    }

    #[must_use]
    pub fn contains_screen_point(self, point: [f32; 2]) -> bool {
        let opposite = self.image_to_screen([
            self.image_dimensions.width as f32,
            self.image_dimensions.height as f32,
        ]);
        point[0] >= self.translation[0]
            && point[1] >= self.translation[1]
            && point[0] <= opposite[0]
            && point[1] <= opposite[1]
    }

    #[must_use]
    pub fn screen_to_image_clamped(self, point: [f32; 2]) -> [f32; 2] {
        [
            ((point[0] - self.translation[0]) / self.image_scale)
                .clamp(0.0, self.image_dimensions.width as f32),
            ((point[1] - self.translation[1]) / self.image_scale)
                .clamp(0.0, self.image_dimensions.height as f32),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleDistanceHandle {
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScaleHandleDrag {
    pub handle: ScaleDistanceHandle,
    pointer_offset_px: [f32; 2],
}

impl ScaleHandleDrag {
    #[must_use]
    pub fn begin(
        transform: BackgroundPreviewTransform,
        points: [[f32; 2]; 2],
        pointer_px: [f32; 2],
    ) -> Option<Self> {
        let handle = scale_handle_at(transform, points, pointer_px)?;
        let index = usize::from(handle == ScaleDistanceHandle::End);
        let center = transform.image_to_screen(points[index]);
        Some(Self {
            handle,
            pointer_offset_px: [pointer_px[0] - center[0], pointer_px[1] - center[1]],
        })
    }

    #[must_use]
    pub fn update(
        self,
        transform: BackgroundPreviewTransform,
        points: [[f32; 2]; 2],
        pointer_px: [f32; 2],
        keep_horizontal_vertical: bool,
    ) -> Option<[[f32; 2]; 2]> {
        drag_scale_handle(
            transform,
            points,
            self.handle,
            [
                pointer_px[0] - self.pointer_offset_px[0],
                pointer_px[1] - self.pointer_offset_px[1],
            ],
            keep_horizontal_vertical,
        )
    }
}

#[must_use]
pub fn scale_handle_at(
    transform: BackgroundPreviewTransform,
    points: [[f32; 2]; 2],
    screen_point: [f32; 2],
) -> Option<ScaleDistanceHandle> {
    if !transform.contains_screen_point(screen_point) {
        return None;
    }
    for (index, handle) in [ScaleDistanceHandle::Start, ScaleDistanceHandle::End]
        .into_iter()
        .enumerate()
    {
        let handle_point = transform.image_to_screen(points[index]);
        if (handle_point[0] - screen_point[0]).abs() <= JAVA_SCALE_HANDLE_HIT_TOLERANCE_PX
            && (handle_point[1] - screen_point[1]).abs() <= JAVA_SCALE_HANDLE_HIT_TOLERANCE_PX
        {
            return Some(handle);
        }
    }
    None
}

/// Returns Java's scale-line update for a handle center already adjusted by
/// the pointer-down delta. The new center is constrained to the image and a
/// Shift drag snaps it horizontal or vertical relative to the fixed endpoint.
#[must_use]
pub fn drag_scale_handle(
    transform: BackgroundPreviewTransform,
    points: [[f32; 2]; 2],
    handle: ScaleDistanceHandle,
    adjusted_screen_point: [f32; 2],
    keep_horizontal_vertical: bool,
) -> Option<[[f32; 2]; 2]> {
    let updated_index = usize::from(handle == ScaleDistanceHandle::End);
    let fixed_index = 1 - updated_index;
    let mut updated = transform.screen_to_image_clamped(adjusted_screen_point);
    let fixed = points[fixed_index];
    let distance_px = (updated[0] - fixed[0]).hypot(updated[1] - fixed[1]) * transform.image_scale;
    if distance_px < JAVA_MIN_SCALE_HANDLE_DISTANCE_PX {
        return None;
    }
    if keep_horizontal_vertical {
        let angle = (fixed[1] - updated[1]).atan2(updated[0] - fixed[0]).abs();
        if angle > std::f32::consts::FRAC_PI_4 && angle <= 3.0 * std::f32::consts::FRAC_PI_4 {
            updated[0] = fixed[0];
        } else {
            updated[1] = fixed[1];
        }
    }
    let mut changed = points;
    changed[updated_index] = updated;
    Some(changed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LargeBackgroundImagePrompt {
    pub original: ImagePixelDimensions,
    pub reduced: ImagePixelDimensions,
}

#[derive(Debug)]
pub struct PreparedBackgroundImage {
    pub loaded: LoadedBackgroundImage,
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
    pub temporary_file: NamedTempFile,
}

impl PreparedBackgroundImage {
    #[must_use]
    pub fn locator(&self) -> &str {
        &self.loaded.image.0
    }

    #[must_use]
    pub fn source(&self) -> ContentRef {
        ContentRef::file(self.temporary_file.path())
    }

    #[must_use]
    pub fn source_entry(&self) -> (String, ContentRef) {
        (self.locator().to_owned(), self.source())
    }
}

/// Owns temporary image files for the lifetime of the open home. Entries are
/// deliberately retained after save because undo may restore a temporary
/// content locator even after the archive contains an embedded copy.
#[derive(Debug, Default)]
pub struct TemporaryBackgroundImageStore {
    entries: BTreeMap<String, PreparedBackgroundImage>,
}

impl TemporaryBackgroundImageStore {
    pub fn insert(&mut self, prepared: PreparedBackgroundImage) -> String {
        let locator = prepared.locator().to_owned();
        self.entries.insert(locator.clone(), prepared);
        locator
    }

    #[must_use]
    pub fn sources(&self) -> BTreeMap<String, ContentRef> {
        self.entries
            .iter()
            .map(|(locator, prepared)| (locator.clone(), prepared.source()))
            .collect()
    }

    #[must_use]
    pub fn preview(&self, locator: &str) -> Option<BackgroundPreviewImage> {
        self.entries
            .get(locator)
            .map(|prepared| BackgroundPreviewImage {
                content_key: locator.to_owned(),
                width: prepared.width,
                height: prepared.height,
                rgba8: prepared.rgba8.clone(),
            })
    }

    #[must_use]
    pub fn contains(&self, locator: &str) -> bool {
        self.entries.contains_key(locator)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Projects a retained temporary image through the same model transform
    /// used by `PlanBackgroundImageResolver`, allowing unsaved homes and redo
    /// of temporary locators to paint without pretending they are ZIP entries.
    #[must_use]
    pub fn resolve_for_home(&self, home: &Home) -> Option<ResolvedPlanBackgroundImage> {
        let (owner, background) = selected_background_image(home)?;
        let preview = self.preview(&background.image.0)?;
        let pixel_scale_cm = background.scale();
        let top_left_cm = glam::Vec2::new(-background.x_origin, -background.y_origin);
        if !pixel_scale_cm.is_finite() || pixel_scale_cm <= 0.0 || !top_left_cm.is_finite() {
            return None;
        }
        let opposite = top_left_cm
            + glam::Vec2::new(
                preview.width as f32 * pixel_scale_cm,
                preview.height as f32 * pixel_scale_cm,
            );
        Some(ResolvedPlanBackgroundImage {
            owner,
            content_key: preview.content_key,
            width_px: preview.width,
            height_px: preview.height,
            rgba8: preview.rgba8,
            pixel_scale_cm,
            top_left_cm,
            bounds_cm: ModelRect::new(top_left_cm.min(opposite), top_left_cm.max(opposite)),
            opacity: JAVA_BACKGROUND_IMAGE_OPACITY,
            interpolation: ImageInterpolation::Bilinear,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundDialogImageOutcome {
    Loaded,
    NeedsLargeImageChoice(LargeBackgroundImagePrompt),
    Cancelled,
}

/// UI-neutral state for the three-card Java wizard. Native chooser and egui
/// painting stay in the desktop shell; state transitions and drag geometry are
/// deterministic and source-testable here.
pub struct BackgroundImageDialogState {
    controller: BackgroundImageWizardController,
    preview: Option<BackgroundPreviewImage>,
    prepared: Option<PreparedBackgroundImage>,
    pending_large_image_path: Option<PathBuf>,
    pending_large_image_prompt: Option<LargeBackgroundImagePrompt>,
    scale_drag: Option<ScaleHandleDrag>,
}

impl BackgroundImageDialogState {
    #[must_use]
    pub fn new(home: &Home) -> Self {
        Self {
            controller: BackgroundImageWizardController::new(home),
            preview: None,
            prepared: None,
            pending_large_image_path: None,
            pending_large_image_prompt: None,
            scale_drag: None,
        }
    }

    #[must_use]
    pub const fn controller(&self) -> &BackgroundImageWizardController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut BackgroundImageWizardController {
        &mut self.controller
    }

    #[must_use]
    pub fn step(&self) -> BackgroundImageWizardStep {
        self.controller.step()
    }

    #[must_use]
    pub const fn preview(&self) -> Option<&BackgroundPreviewImage> {
        self.preview.as_ref()
    }

    #[must_use]
    pub const fn pending_large_image_prompt(&self) -> Option<&LargeBackgroundImagePrompt> {
        self.pending_large_image_prompt.as_ref()
    }

    #[must_use]
    pub fn is_modification(&self) -> bool {
        self.controller.old_image().is_some()
    }

    pub fn load_existing_preview(
        &mut self,
        preview: BackgroundPreviewImage,
    ) -> Result<(), BackgroundImageControllerError> {
        self.controller.load_existing_image(preview.dimensions())?;
        self.preview = Some(preview);
        self.prepared = None;
        self.pending_large_image_path = None;
        self.pending_large_image_prompt = None;
        Ok(())
    }

    pub fn choose_image(
        &mut self,
        path: impl AsRef<Path>,
    ) -> Result<BackgroundDialogImageOutcome, BackgroundImagePrepareError> {
        self.load_chosen_path(path.as_ref(), None)
    }

    pub fn resolve_large_image_choice(
        &mut self,
        choice: LargeBackgroundImageChoice,
    ) -> Result<BackgroundDialogImageOutcome, BackgroundImagePrepareError> {
        let Some(path) = self.pending_large_image_path.clone() else {
            return Ok(BackgroundDialogImageOutcome::Cancelled);
        };
        self.load_chosen_path(&path, Some(choice))
    }

    fn load_chosen_path(
        &mut self,
        path: &Path,
        choice: Option<LargeBackgroundImageChoice>,
    ) -> Result<BackgroundDialogImageOutcome, BackgroundImagePrepareError> {
        match prepare_background_image(path, choice)? {
            BackgroundImagePrepareOutcome::NeedsLargeImageChoice(prompt) => {
                self.pending_large_image_path = Some(path.to_owned());
                self.pending_large_image_prompt = Some(prompt);
                Ok(BackgroundDialogImageOutcome::NeedsLargeImageChoice(prompt))
            }
            BackgroundImagePrepareOutcome::Prepared(prepared) => {
                self.controller.load_new_image(prepared.loaded.clone())?;
                self.preview = Some(BackgroundPreviewImage {
                    content_key: prepared.locator().to_owned(),
                    width: prepared.width,
                    height: prepared.height,
                    rgba8: prepared.rgba8.clone(),
                });
                self.prepared = Some(prepared);
                self.pending_large_image_path = None;
                self.pending_large_image_prompt = None;
                Ok(BackgroundDialogImageOutcome::Loaded)
            }
            BackgroundImagePrepareOutcome::Cancelled => {
                self.pending_large_image_path = None;
                self.pending_large_image_prompt = None;
                Ok(BackgroundDialogImageOutcome::Cancelled)
            }
        }
    }

    pub fn begin_scale_drag(
        &mut self,
        transform: BackgroundPreviewTransform,
        pointer_px: [f32; 2],
    ) -> bool {
        self.scale_drag = ScaleHandleDrag::begin(
            transform,
            self.controller.scale_distance_points(),
            pointer_px,
        );
        self.scale_drag.is_some()
    }

    pub fn update_scale_drag(
        &mut self,
        transform: BackgroundPreviewTransform,
        pointer_px: [f32; 2],
        keep_horizontal_vertical: bool,
    ) -> bool {
        let Some(points) = self.scale_drag.and_then(|drag| {
            drag.update(
                transform,
                self.controller.scale_distance_points(),
                pointer_px,
                keep_horizontal_vertical,
            )
        }) else {
            return false;
        };
        self.controller.set_scale_distance_points(points);
        true
    }

    pub fn end_scale_drag(&mut self) {
        self.scale_drag = None;
    }

    pub fn set_origin_from_screen(
        &mut self,
        transform: BackgroundPreviewTransform,
        pointer_px: [f32; 2],
    ) -> Result<[f32; 2], BackgroundImageControllerError> {
        let pixel = transform.screen_to_image_clamped(pointer_px);
        self.controller
            .set_origin_from_image_pixel(pixel[0], pixel[1])
    }

    pub fn finish(
        &mut self,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<Option<PreparedBackgroundImage>, BackgroundImageControllerError> {
        self.controller.finish(home, history)?;
        Ok(self.prepared.take())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BackgroundWizardUiAction {
    #[default]
    None,
    ChooseImage,
    Finish,
    Cancel,
}

/// Egui shell for the source three-step wizard. It owns only transient view
/// state; all model transitions remain in `BackgroundImageDialogState` and the
/// command-layer controller.
pub struct BackgroundImageWizardDialog {
    state: BackgroundImageDialogState,
    wizard_icon: Option<egui::TextureHandle>,
    texture_key: Option<String>,
    texture: Option<egui::TextureHandle>,
    scale_distance_text: String,
    origin_drag_active: bool,
    initial_position_pending: bool,
    error: Option<String>,
}

impl BackgroundImageWizardDialog {
    #[must_use]
    pub fn new(home: &Home) -> Self {
        Self {
            state: BackgroundImageDialogState::new(home),
            wizard_icon: None,
            texture_key: None,
            texture: None,
            scale_distance_text: String::new(),
            origin_drag_active: false,
            initial_position_pending: true,
            error: None,
        }
    }

    #[must_use]
    pub const fn state(&self) -> &BackgroundImageDialogState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut BackgroundImageDialogState {
        &mut self.state
    }

    pub fn load_existing_preview(
        &mut self,
        preview: BackgroundPreviewImage,
    ) -> Result<(), BackgroundImageControllerError> {
        self.state.load_existing_preview(preview)?;
        self.sync_scale_distance_text();
        Ok(())
    }

    pub fn choose_image(
        &mut self,
        path: impl AsRef<Path>,
    ) -> Result<BackgroundDialogImageOutcome, BackgroundImagePrepareError> {
        let outcome = self.state.choose_image(path)?;
        if outcome == BackgroundDialogImageOutcome::Loaded {
            self.texture_key = None;
            self.texture = None;
            self.sync_scale_distance_text();
        }
        Ok(outcome)
    }

    pub fn finish(
        &mut self,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<Option<PreparedBackgroundImage>, BackgroundImageControllerError> {
        self.state.finish(home, history)
    }

    pub fn set_error(&mut self, error: impl Into<String>) {
        self.error = Some(error.into());
    }

    fn sync_scale_distance_text(&mut self) {
        self.scale_distance_text = self
            .state
            .controller()
            .scale_distance()
            .map_or_else(String::new, |value| format!("{value:.1}"));
    }

    fn ensure_texture(&mut self, ctx: &egui::Context) {
        let Some(preview) = self.state.preview() else {
            self.texture_key = None;
            self.texture = None;
            return;
        };
        if self.texture_key.as_deref() == Some(&preview.content_key) && self.texture.is_some() {
            return;
        }
        self.texture = Some(ctx.load_texture(
            format!("background-wizard-{}", preview.content_key),
            egui::ColorImage::from_rgba_unmultiplied(
                [preview.width as usize, preview.height as usize],
                &preview.rgba8,
            ),
            egui::TextureOptions::LINEAR,
        ));
        self.texture_key = Some(preview.content_key.clone());
    }

    fn ensure_wizard_icon(&mut self, ctx: &egui::Context) {
        if self.wizard_icon.is_some() {
            return;
        }
        let bytes = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/viewcontroller/resources/backgroundImageWizard.png"
        ));
        let Ok(image) = image::load_from_memory(bytes) else {
            return;
        };
        let image = image.to_rgba8();
        let dimensions = [image.width() as usize, image.height() as usize];
        self.wizard_icon = Some(ctx.load_texture(
            "background-image-wizard-step-icon",
            egui::ColorImage::from_rgba_unmultiplied(dimensions, image.as_raw()),
            egui::TextureOptions::LINEAR,
        ));
    }

    fn paint_wizard_rail(&self, ui: &mut egui::Ui, size: Vec2) {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let painter = ui.painter_at(rect);
        const BANDS: usize = 96;
        let top = [0_u8, 163, 229];
        let bottom = [110_u8, 208, 196];
        for band in 0..BANDS {
            let t0 = band as f32 / BANDS as f32;
            let t1 = (band + 1) as f32 / BANDS as f32;
            let color = Color32::from_rgb(
                ((1.0 - t0) * f32::from(top[0]) + t0 * f32::from(bottom[0])) as u8,
                ((1.0 - t0) * f32::from(top[1]) + t0 * f32::from(bottom[1])) as u8,
                ((1.0 - t0) * f32::from(top[2]) + t0 * f32::from(bottom[2])) as u8,
            );
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(rect.left(), egui::lerp(rect.y_range(), t0)),
                    Pos2::new(rect.right(), egui::lerp(rect.y_range(), t1)),
                ),
                0.0,
                color,
            );
        }
        if let Some(icon) = self.wizard_icon.as_ref() {
            let source_size = icon.size_vec2();
            let scale = ((rect.width() - 12.0) / source_size.x).min(1.0);
            let image_size = source_size * scale;
            let image_rect = Rect::from_center_size(rect.center(), image_size);
            painter.image(
                icon.id(),
                image_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }

    fn preview_transform(&self, rect: Rect) -> Option<BackgroundPreviewTransform> {
        let preview = self.state.preview()?;
        let mut transform =
            BackgroundPreviewTransform::fit(rect.width(), rect.height(), preview.dimensions());
        transform.translation[0] += rect.left();
        transform.translation[1] += rect.top();
        Some(transform)
    }

    fn paint_image_preview(
        &mut self,
        ui: &mut egui::Ui,
        available: Vec2,
        interactive: bool,
        strings: &PlanDialogLocalization,
    ) -> (egui::Response, Option<BackgroundPreviewTransform>) {
        let sense = if interactive {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(available.max(Vec2::splat(120.0)), sense);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_gray(230));
        let Some(transform) = self.preview_transform(rect) else {
            let _ = strings;
            return (response, None);
        };
        if let Some(texture) = self.texture.as_ref() {
            let opposite = transform.image_to_screen([
                transform.image_dimensions.width as f32,
                transform.image_dimensions.height as f32,
            ]);
            let image_rect = Rect::from_min_max(
                Pos2::new(transform.translation[0], transform.translation[1]),
                Pos2::new(opposite[0], opposite[1]),
            );
            let tint = if self.state.step() == BackgroundImageWizardStep::Choice {
                Color32::WHITE
            } else {
                Color32::from_white_alpha(128)
            };
            painter.image(
                texture.id(),
                image_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                tint,
            );
        }
        (response, Some(transform))
    }

    fn show_choice_step(&mut self, ui: &mut egui::Ui, strings: &PlanDialogLocalization) -> bool {
        ui.label(if self.state.is_modification() {
            strings.text(BACKGROUND_IMAGE_PANEL, "imageChangeLabel.text")
        } else {
            strings.text(BACKGROUND_IMAGE_PANEL, "imageChoiceLabel.text")
        });
        let choose = ui
            .button(if self.state.preview().is_some() {
                strings.text(BACKGROUND_IMAGE_PANEL, "imageChangeButton.text")
            } else {
                strings.text(BACKGROUND_IMAGE_PANEL, "imageChoiceButton.text")
            })
            .clicked();
        ui.add_space(6.0);
        let size = Vec2::new(ui.available_width(), ui.available_height().max(240.0));
        self.paint_image_preview(ui, size, false, strings);
        choose
    }

    fn show_scale_step(&mut self, ui: &mut egui::Ui, strings: &PlanDialogLocalization) {
        ui.label(strings.text(BACKGROUND_IMAGE_PANEL, "scaleLabel.text"));
        ui.horizontal(|ui| {
            ui.label(strings.text(BACKGROUND_IMAGE_PANEL, "scaleDistanceLabel.text"));
            let response = ui
                .add(egui::TextEdit::singleline(&mut self.scale_distance_text).desired_width(90.0));
            if response.changed() {
                let value = self
                    .scale_distance_text
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .filter(|value| value.is_finite() && *value > 0.0);
                self.state.controller_mut().set_scale_distance(value);
            }
        });
        ui.add_space(5.0);
        let size = Vec2::new(ui.available_width(), ui.available_height().max(240.0));
        let (response, transform) = self.paint_image_preview(ui, size, true, strings);
        let Some(transform) = transform else {
            return;
        };
        let points = self.state.controller().scale_distance_points();
        let start = transform.image_to_screen(points[0]);
        let end = transform.image_to_screen(points[1]);
        let start = Pos2::new(start[0], start[1]);
        let end = Pos2::new(end[0], end[1]);
        let painter = ui.painter();
        let selection = Color32::from_rgb(40, 89, 208);
        painter.line_segment([start, end], Stroke::new(5.0, selection));
        let direction = end - start;
        let normal = if direction.length_sq() > 0.0 {
            Vec2::new(-direction.y, direction.x).normalized() * 5.0
        } else {
            Vec2::Y * 5.0
        };
        painter.line_segment(
            [start - normal, start + normal],
            Stroke::new(1.0, selection),
        );
        painter.line_segment([end - normal, end + normal], Stroke::new(1.0, selection));

        if let Some(pointer) = response.hover_pos()
            && scale_handle_at(transform, points, [pointer.x, pointer.y]).is_some()
        {
            ui.output_mut(|output| output.cursor_icon = egui::CursorIcon::Crosshair);
        }
        if response.drag_started()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            self.state
                .begin_scale_drag(transform, [pointer.x, pointer.y]);
        }
        if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let shift = ui.input(|input| input.modifiers.shift);
            self.state
                .update_scale_drag(transform, [pointer.x, pointer.y], shift);
        }
        if response.drag_stopped() {
            self.state.end_scale_drag();
        }
    }

    fn show_origin_step(&mut self, ui: &mut egui::Ui, strings: &PlanDialogLocalization) {
        ui.label(strings.text(BACKGROUND_IMAGE_PANEL, "originLabel.text"));
        let mut origin = self.state.controller().origin();
        ui.horizontal(|ui| {
            ui.label(strings.text(BACKGROUND_IMAGE_PANEL, "xOriginLabel.text"));
            let x_changed = ui
                .add(egui::DragValue::new(&mut origin[0]).speed(0.1))
                .changed();
            ui.add_space(12.0);
            ui.label(strings.text(BACKGROUND_IMAGE_PANEL, "yOriginLabel.text"));
            let y_changed = ui
                .add(egui::DragValue::new(&mut origin[1]).speed(0.1))
                .changed();
            if x_changed || y_changed {
                self.state.controller_mut().set_origin(origin[0], origin[1]);
            }
        });
        ui.add_space(5.0);
        let size = Vec2::new(ui.available_width(), ui.available_height().max(240.0));
        let (response, transform) = self.paint_image_preview(ui, size, true, strings);
        let Some(transform) = transform else {
            return;
        };
        if response
            .hover_pos()
            .is_some_and(|pointer| transform.contains_screen_point([pointer.x, pointer.y]))
        {
            ui.output_mut(|output| output.cursor_icon = egui::CursorIcon::Crosshair);
        }
        if response.drag_started()
            && let Some(pointer) = response.interact_pointer_pos()
            && transform.contains_screen_point([pointer.x, pointer.y])
        {
            self.origin_drag_active = true;
            let _ = self
                .state
                .set_origin_from_screen(transform, [pointer.x, pointer.y]);
        }
        if response.dragged()
            && self.origin_drag_active
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let _ = self
                .state
                .set_origin_from_screen(transform, [pointer.x, pointer.y]);
        }
        if response.drag_stopped() {
            self.origin_drag_active = false;
        }
        if response.clicked()
            && let Some(pointer) = response.interact_pointer_pos()
            && transform.contains_screen_point([pointer.x, pointer.y])
        {
            let _ = self
                .state
                .set_origin_from_screen(transform, [pointer.x, pointer.y]);
        }

        let origin = self.state.controller().origin();
        if let Ok(scale_cm_per_pixel) = self.state.controller().calibrated_scale() {
            let point = transform.image_to_screen([
                origin[0] / scale_cm_per_pixel,
                origin[1] / scale_cm_per_pixel,
            ]);
            let point = Pos2::new(point[0], point[1]);
            let selection = Color32::from_rgb(40, 89, 208);
            let painter = ui.painter();
            painter.circle_filled(point, 4.0, selection);
            painter.line_segment(
                [point - Vec2::X * 8.0, point + Vec2::X * 8.0],
                Stroke::new(1.0, selection),
            );
            painter.line_segment(
                [point - Vec2::Y * 8.0, point + Vec2::Y * 8.0],
                Stroke::new(1.0, selection),
            );
        }
    }

    /// Displays one modal frame and returns an external action for native
    /// image selection or model commit.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        strings: &PlanDialogLocalization,
    ) -> BackgroundWizardUiAction {
        self.ensure_texture(ctx);
        self.ensure_wizard_icon(ctx);
        let mut action = BackgroundWizardUiAction::None;
        let mut open = true;
        let title = strings.text(BACKGROUND_IMAGE_CONTROLLER, "wizard.title");
        let backdrop = ctx.content_rect();
        egui::Area::new(egui::Id::new("background_image_wizard_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(backdrop.min)
            .movable(false)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(backdrop.size(), Sense::click_and_drag());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(80));
            });
        let mut window = theme::window(title)
            .id(egui::Id::new("background_image_wizard"))
            .order(egui::Order::Foreground)
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size(Vec2::new(640.0, 540.0))
            .min_size(Vec2::new(480.0, 430.0));
        if self.initial_position_pending {
            window = window.current_pos(backdrop.center() - Vec2::new(320.0, 270.0));
            self.initial_position_pending = false;
        }
        window.show(ctx, |ui| {
            theme::apply(ui);
            if let Some(prompt) = self.state.pending_large_image_prompt().copied() {
                ui.heading(strings.text(BACKGROUND_IMAGE_PANEL, "reduceImageSize.title"));
                ui.label(strings.format_text(
                    BACKGROUND_IMAGE_PANEL,
                    "reduceImageSize.message",
                    &[
                        FormatArg::Integer(i64::from(prompt.original.width)),
                        FormatArg::Integer(i64::from(prompt.original.height)),
                        FormatArg::Integer(i64::from(prompt.reduced.width)),
                        FormatArg::Integer(i64::from(prompt.reduced.height)),
                    ],
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    for (label, choice) in [
                        (
                            strings.text(BACKGROUND_IMAGE_PANEL, "reduceImageSize.reduceSize"),
                            LargeBackgroundImageChoice::Reduce,
                        ),
                        (
                            strings.text(BACKGROUND_IMAGE_PANEL, "reduceImageSize.keepUnchanged"),
                            LargeBackgroundImageChoice::KeepUnchanged,
                        ),
                        (
                            strings.text(BACKGROUND_IMAGE_PANEL, "reduceImageSize.cancel"),
                            LargeBackgroundImageChoice::Cancel,
                        ),
                    ] {
                        if ui.button(label).clicked() {
                            match self.state.resolve_large_image_choice(choice) {
                                Ok(BackgroundDialogImageOutcome::Loaded) => {
                                    self.texture_key = None;
                                    self.texture = None;
                                    self.sync_scale_distance_text();
                                }
                                Ok(_) => {}
                                Err(error) => self.error = Some(error.to_string()),
                            }
                        }
                    }
                });
                return;
            }

            let body_height = (ui.available_height() - 46.0).max(300.0);
            ui.allocate_ui(Vec2::new(ui.available_width(), body_height), |ui| {
                ui.horizontal_top(|ui| {
                    self.paint_wizard_rail(ui, Vec2::new(196.0, body_height));
                    ui.add_space(4.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), body_height),
                        Layout::top_down(Align::Min),
                        |ui| {
                            let choose = match self.state.step() {
                                BackgroundImageWizardStep::Choice => {
                                    self.show_choice_step(ui, strings)
                                }
                                BackgroundImageWizardStep::Scale => {
                                    self.show_scale_step(ui, strings);
                                    false
                                }
                                BackgroundImageWizardStep::Origin => {
                                    self.show_origin_step(ui, strings);
                                    false
                                }
                            };
                            if choose {
                                action = BackgroundWizardUiAction::ChooseImage;
                            }
                        },
                    );
                });
            });
            if let Some(error) = self.error.as_ref() {
                ui.colored_label(Color32::from_rgb(170, 30, 30), error);
            }
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button(strings.text(WIZARD_PANE, "cancelOption"))
                    .clicked()
                {
                    action = BackgroundWizardUiAction::Cancel;
                }
                let final_step = self.state.step() == BackgroundImageWizardStep::Origin;
                let next = ui.add_enabled(
                    self.state.controller().can_go_next(),
                    egui::Button::new(if final_step {
                        strings.text(WIZARD_PANE, "finishOptionButton.text")
                    } else {
                        strings.text(WIZARD_PANE, "nextOptionButton.text")
                    }),
                );
                if next.clicked() {
                    if final_step {
                        action = BackgroundWizardUiAction::Finish;
                    } else {
                        self.state.controller_mut().go_next();
                    }
                }
                let back = ui.add_enabled(
                    self.state.step() != BackgroundImageWizardStep::Choice,
                    egui::Button::new(strings.text(WIZARD_PANE, "backOptionButton.text")),
                );
                if back.clicked() {
                    self.state.controller_mut().go_back();
                }
            });
        });
        if !open || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            BackgroundWizardUiAction::Cancel
        } else {
            action
        }
    }
}

#[derive(Debug)]
pub enum BackgroundImagePrepareOutcome {
    NeedsLargeImageChoice(LargeBackgroundImagePrompt),
    Prepared(PreparedBackgroundImage),
    Cancelled,
}

#[derive(Debug, Error)]
pub enum BackgroundImagePrepareError {
    #[error("couldn't read background image {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("background image is larger than the {limit}-byte encoded limit")]
    EncodedLimit { limit: u64 },
    #[error("the selected file isn't a supported image: {0}")]
    Decode(#[source] image::ImageError),
    #[error("background image dimensions {width}x{height} exceed the decoder limits")]
    DimensionLimit { width: u32, height: u32 },
    #[error("background image decoded storage exceeds {limit} bytes")]
    DecodedLimit { limit: u64 },
    #[error(transparent)]
    Controller(#[from] sh3d_command::BackgroundImageControllerError),
    #[error("couldn't create temporary background-image content: {0}")]
    Temporary(#[source] std::io::Error),
    #[error("couldn't encode reduced background-image content: {0}")]
    Encode(#[source] image::ImageError),
    #[error("couldn't open background-image content: {0}")]
    Content(#[from] sh3d_content::ContentError),
}

/// Returns the image controlled by the Plan menu. Unlike the plan painter's
/// same-elevation precedence, actions always address the selected level's own
/// image (or the legacy home image when no level is selected).
#[must_use]
pub fn selected_owner_background_image(home: &Home) -> Option<&BackgroundImage> {
    match &home.selected_level_id {
        Some(id) => home
            .levels
            .iter()
            .find(|level| &level.id == id)
            .and_then(|level| level.background_image.as_ref()),
        None => home.background_image.as_ref(),
    }
}

pub fn decode_background_preview(
    content_key: impl Into<String>,
    source: &ContentRef,
) -> Result<BackgroundPreviewImage, BackgroundImagePrepareError> {
    let mut encoded = Vec::new();
    source
        .open()?
        .take(MAX_BACKGROUND_IMAGE_ENCODED_BYTES.saturating_add(1))
        .read_to_end(&mut encoded)
        .map_err(|source| BackgroundImagePrepareError::Read {
            path: PathBuf::from("<content>"),
            source,
        })?;
    if encoded.len() as u64 > MAX_BACKGROUND_IMAGE_ENCODED_BYTES {
        return Err(BackgroundImagePrepareError::EncodedLimit {
            limit: MAX_BACKGROUND_IMAGE_ENCODED_BYTES,
        });
    }
    let decoded = decode_bounded(&encoded)?;
    Ok(BackgroundPreviewImage {
        content_key: content_key.into(),
        width: decoded.width(),
        height: decoded.height(),
        rgba8: decoded.to_rgba8().into_raw(),
    })
}

/// Reads image metadata without decoding the full pixel payload.  A `None`
/// choice returns the source-derived confirmation request for a large image.
pub fn prepare_background_image(
    path: impl AsRef<Path>,
    large_image_choice: Option<LargeBackgroundImageChoice>,
) -> Result<BackgroundImagePrepareOutcome, BackgroundImagePrepareError> {
    let path = path.as_ref();
    let encoded = read_bounded(path)?;
    let dimensions = image_dimensions(&encoded)?;
    let decision = if u64::from(dimensions.width) * u64::from(dimensions.height)
        > sh3d_command::LARGE_BACKGROUND_IMAGE_PIXEL_THRESHOLD
    {
        let Some(choice) = large_image_choice else {
            let BackgroundImageLoadDecision::ReduceTo(reduced) =
                background_image_load_decision(dimensions, LargeBackgroundImageChoice::Reduce)?
            else {
                unreachable!("a source-large image always produces a reduction size")
            };
            return Ok(BackgroundImagePrepareOutcome::NeedsLargeImageChoice(
                LargeBackgroundImagePrompt {
                    original: dimensions,
                    reduced,
                },
            ));
        };
        background_image_load_decision(dimensions, choice)?
    } else {
        BackgroundImageLoadDecision::Accept(dimensions)
    };

    match decision {
        BackgroundImageLoadDecision::Cancel => Ok(BackgroundImagePrepareOutcome::Cancelled),
        BackgroundImageLoadDecision::Accept(_) => {
            let decoded = decode_bounded(&encoded)?;
            build_prepared(encoded, decoded, dimensions)
        }
        BackgroundImageLoadDecision::ReduceTo(reduced) => {
            let decoded = decode_bounded(&encoded)?;
            let opaque = !decoded.color().has_alpha();
            // Java renders into an exact reduced-size BufferedImage with the
            // quality rendering hint. Catmull-Rom is the closest deterministic
            // image-rs resampler to that high-quality desktop path.
            let reduced_image =
                decoded.resize_exact(reduced.width, reduced.height, FilterType::CatmullRom);
            let reduced_bytes = encode_reduced(&reduced_image, opaque)?;
            build_prepared(reduced_bytes, reduced_image, reduced)
        }
    }
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, BackgroundImagePrepareError> {
    let file = std::fs::File::open(path).map_err(|source| BackgroundImagePrepareError::Read {
        path: path.to_owned(),
        source,
    })?;
    let mut bytes = Vec::new();
    file.take(MAX_BACKGROUND_IMAGE_ENCODED_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| BackgroundImagePrepareError::Read {
            path: path.to_owned(),
            source,
        })?;
    if bytes.len() as u64 > MAX_BACKGROUND_IMAGE_ENCODED_BYTES {
        return Err(BackgroundImagePrepareError::EncodedLimit {
            limit: MAX_BACKGROUND_IMAGE_ENCODED_BYTES,
        });
    }
    Ok(bytes)
}

fn reader(encoded: &[u8]) -> Result<ImageReader<Cursor<&[u8]>>, BackgroundImagePrepareError> {
    let mut reader = ImageReader::new(Cursor::new(encoded))
        .with_guessed_format()
        .map_err(|source| BackgroundImagePrepareError::Read {
            path: PathBuf::from("<memory>"),
            source,
        })?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_BACKGROUND_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_BACKGROUND_IMAGE_DIMENSION);
    limits.max_alloc = Some(MAX_BACKGROUND_IMAGE_DECODED_BYTES);
    reader.limits(limits);
    Ok(reader)
}

fn image_dimensions(encoded: &[u8]) -> Result<ImagePixelDimensions, BackgroundImagePrepareError> {
    let (width, height) = reader(encoded)?
        .into_dimensions()
        .map_err(BackgroundImagePrepareError::Decode)?;
    validate_decoded_dimensions(width, height)?;
    Ok(ImagePixelDimensions { width, height })
}

fn decode_bounded(encoded: &[u8]) -> Result<DynamicImage, BackgroundImagePrepareError> {
    let image = reader(encoded)?
        .decode()
        .map_err(BackgroundImagePrepareError::Decode)?;
    validate_decoded_dimensions(image.width(), image.height())?;
    Ok(image)
}

fn validate_decoded_dimensions(width: u32, height: u32) -> Result<(), BackgroundImagePrepareError> {
    if width == 0
        || height == 0
        || width > MAX_BACKGROUND_IMAGE_DIMENSION
        || height > MAX_BACKGROUND_IMAGE_DIMENSION
    {
        return Err(BackgroundImagePrepareError::DimensionLimit { width, height });
    }
    let decoded_bytes = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4);
    if decoded_bytes > MAX_BACKGROUND_IMAGE_DECODED_BYTES {
        return Err(BackgroundImagePrepareError::DecodedLimit {
            limit: MAX_BACKGROUND_IMAGE_DECODED_BYTES,
        });
    }
    Ok(())
}

fn build_prepared(
    encoded: Vec<u8>,
    image: DynamicImage,
    dimensions: ImagePixelDimensions,
) -> Result<BackgroundImagePrepareOutcome, BackgroundImagePrepareError> {
    let mut temporary_file = Builder::new()
        .prefix("background")
        .suffix(".tmp")
        .tempfile()
        .map_err(BackgroundImagePrepareError::Temporary)?;
    temporary_file
        .write_all(&encoded)
        .and_then(|()| temporary_file.flush())
        .map_err(BackgroundImagePrepareError::Temporary)?;
    let locator = temporary_file.path().to_string_lossy().into_owned();
    Ok(BackgroundImagePrepareOutcome::Prepared(
        PreparedBackgroundImage {
            loaded: LoadedBackgroundImage {
                image: ContentProperty(locator),
                source_dimensions: dimensions,
                // Sweet Home 3D r9047 doesn't expose image rotation in this
                // wizard. Physical rotation remains available to future
                // platform importers through the command-layer contract.
                rotation: BackgroundImageRotation::None,
            },
            width: dimensions.width,
            height: dimensions.height,
            rgba8: image.to_rgba8().into_raw(),
            temporary_file,
        },
    ))
}

fn encode_reduced(
    image: &DynamicImage,
    opaque: bool,
) -> Result<Vec<u8>, BackgroundImagePrepareError> {
    let mut bytes = Vec::new();
    if opaque {
        JpegEncoder::new(&mut bytes)
            .encode_image(image)
            .map_err(BackgroundImagePrepareError::Encode)?;
    } else {
        let rgba = image.to_rgba8();
        PngEncoder::new(&mut bytes)
            .write_image(
                rgba.as_raw(),
                image.width(),
                image.height(),
                ExtendedColorType::Rgba8,
            )
            .map_err(BackgroundImagePrepareError::Encode)?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use sh3d_command::BackgroundImageWizardController;
    use sh3d_io::{Sh3dContentMode, Sh3dWriteOptions, write_sh3d};
    use sh3d_undo::ContextUndoHistory;
    use std::collections::BTreeMap;
    use std::io::Cursor;
    use zip::ZipArchive;

    fn write_png(path: &Path, width: u32, height: u32) {
        let image = ImageBuffer::from_fn(width, height, |x, y| {
            Rgba([(x * 13) as u8, (y * 17) as u8, 99, 180])
        });
        image.save(path).unwrap();
    }

    #[test]
    fn copies_decodes_and_owns_temporary_content_until_drop() {
        let source = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
        write_png(source.path(), 8, 4);
        let BackgroundImagePrepareOutcome::Prepared(prepared) =
            prepare_background_image(source.path(), None).unwrap()
        else {
            panic!("small image should be accepted without a prompt")
        };
        assert_eq!((prepared.width, prepared.height), (8, 4));
        assert_eq!(prepared.rgba8.len(), 8 * 4 * 4);
        assert_eq!(
            prepared.loaded.source_dimensions,
            ImagePixelDimensions {
                width: 8,
                height: 4
            }
        );
        assert_eq!(prepared.loaded.rotation, BackgroundImageRotation::None);
        assert!(prepared.temporary_file.path().exists());
        assert_eq!(prepared.source_entry().0, prepared.locator());
        let decoded = decode_background_preview(prepared.locator(), &prepared.source()).unwrap();
        assert_eq!((decoded.width, decoded.height), (8, 4));
        let temporary_path = prepared.temporary_file.path().to_owned();
        drop(prepared);
        assert!(!temporary_path.exists());
    }

    #[test]
    fn accepted_temporary_content_is_embedded_and_rebound_on_save() {
        let source = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
        write_png(source.path(), 8, 4);
        let BackgroundImagePrepareOutcome::Prepared(prepared) =
            prepare_background_image(source.path(), None).unwrap()
        else {
            panic!("small image should be accepted without a prompt")
        };
        let source_entry = prepared.source_entry();
        let mut home = sh3d_core::Home::default();
        let mut wizard = BackgroundImageWizardController::new(&home);
        wizard.load_new_image(prepared.loaded.clone()).unwrap();
        wizard.set_scale_distance(Some(100.0));
        let mut history = ContextUndoHistory::default();
        wizard.finish(&mut home, &mut history).unwrap();

        let options = Sh3dWriteOptions {
            content: Sh3dContentMode::IncludeTemporaryContent(BTreeMap::from([source_entry])),
            ..Default::default()
        };
        let archive = write_sh3d(Cursor::new(Vec::new()), &home, &options).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(archive.into_inner())).unwrap();
        assert!(archive.by_name("0").is_ok());
        let mut xml = String::new();
        archive
            .by_name("Home.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains("<backgroundImage image='0'"));
    }

    #[test]
    fn rejects_non_images_without_leaving_temporary_content() {
        let source = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(source.path(), b"not an image").unwrap();
        assert!(matches!(
            prepare_background_image(source.path(), None),
            Err(BackgroundImagePrepareError::Decode(_))
        ));
    }

    #[test]
    fn preview_hit_drag_clamp_alignment_and_minimum_match_java_pixels() {
        let transform = BackgroundPreviewTransform::fit(
            300.0,
            200.0,
            ImagePixelDimensions {
                width: 100,
                height: 100,
            },
        );
        assert_eq!(transform.translation, [50.0, 0.0]);
        assert_eq!(transform.image_scale, 2.0);
        let points = [[10.0, 50.0], [90.0, 50.0]];
        assert_eq!(
            scale_handle_at(transform, points, [72.9, 102.9]),
            Some(ScaleDistanceHandle::Start)
        );
        assert_eq!(scale_handle_at(transform, points, [74.0, 104.0]), None);

        let moved = drag_scale_handle(
            transform,
            points,
            ScaleDistanceHandle::End,
            [400.0, 20.0],
            false,
        )
        .unwrap();
        assert_eq!(moved[1], [100.0, 10.0]);

        let aligned = drag_scale_handle(
            transform,
            points,
            ScaleDistanceHandle::End,
            transform.image_to_screen([65.0, 80.0]),
            true,
        )
        .unwrap();
        assert_eq!(aligned[1], [65.0, 50.0]);

        assert!(
            drag_scale_handle(
                transform,
                points,
                ScaleDistanceHandle::End,
                transform.image_to_screen([10.5, 50.0]),
                false,
            )
            .is_none()
        );

        let drag = ScaleHandleDrag::begin(
            transform,
            points,
            // Press two pixels down and right from the center, still in the
            // source 3px hit square.
            [72.0, 102.0],
        )
        .unwrap();
        let offset_preserved = drag
            .update(transform, points, [112.0, 142.0], false)
            .unwrap();
        assert_eq!(offset_preserved[0], [30.0, 70.0]);
    }

    #[test]
    fn dialog_state_owns_new_content_projects_origin_and_finishes_one_edit() {
        let source = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
        write_png(source.path(), 100, 50);
        let mut home = sh3d_core::Home::default();
        let mut dialog = BackgroundImageDialogState::new(&home);
        assert_eq!(dialog.step(), BackgroundImageWizardStep::Choice);
        assert_eq!(
            dialog.choose_image(source.path()).unwrap(),
            BackgroundDialogImageOutcome::Loaded
        );
        assert!(dialog.preview().is_some());
        assert!(dialog.controller_mut().go_next());
        dialog.controller_mut().set_scale_distance(Some(200.0));
        assert!(dialog.controller_mut().go_next());

        let transform =
            BackgroundPreviewTransform::fit(400.0, 200.0, dialog.preview().unwrap().dimensions());
        let origin = dialog
            .set_origin_from_screen(transform, transform.image_to_screen([25.0, 10.0]))
            .unwrap();
        // 200cm / 80px calibration = 2.5cm per pixel.
        assert_eq!(origin, [62.5, 25.0]);

        let mut history = ContextUndoHistory::new();
        let prepared = dialog.finish(&mut home, &mut history).unwrap().unwrap();
        let locator = prepared.locator().to_owned();
        assert_eq!(home.background_image.as_ref().unwrap().image.0, locator);
        assert_eq!(history.past_len(), 1);
        let mut store = TemporaryBackgroundImageStore::default();
        store.insert(prepared);
        assert!(store.contains(&locator));
        assert!(store.sources()[&locator].sha1().is_ok());
        assert_eq!(store.preview(&locator).unwrap().rgba8.len(), 100 * 50 * 4);
        let resolved = store.resolve_for_home(&home).unwrap();
        assert_eq!(resolved.pixel_scale_cm, 2.5);
        assert_eq!(resolved.top_left_cm, glam::Vec2::new(-62.5, -25.0));
        history.undo(&mut home).unwrap();
        assert!(home.background_image.is_none());
        assert!(
            store.contains(&locator),
            "undo may redo the temporary locator"
        );
    }

    #[test]
    fn replacing_pending_large_image_choice_drops_cancel_without_mutating_wizard() {
        // This avoids allocating a 10M-pixel decoded image: a PNG header is
        // enough for the metadata-first branch and Cancel never decodes it.
        let source = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
        let mut encoded = Vec::new();
        PngEncoder::new(&mut encoded)
            .write_image(&[0; 4], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();
        // Patch IHDR dimensions to 4000x3000 and its CRC so image metadata is
        // authoritative without a large backing allocation.
        encoded[16..20].copy_from_slice(&4_000_u32.to_be_bytes());
        encoded[20..24].copy_from_slice(&3_000_u32.to_be_bytes());
        let crc = encoded[12..29].iter().fold(!0_u32, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |value, _| {
                (value >> 1) ^ (0xedb8_8320_u32 & (0_u32.wrapping_sub(value & 1)))
            })
        }) ^ !0_u32;
        encoded[29..33].copy_from_slice(&crc.to_be_bytes());
        std::fs::write(source.path(), encoded).unwrap();

        let home = sh3d_core::Home::default();
        let mut dialog = BackgroundImageDialogState::new(&home);
        let BackgroundDialogImageOutcome::NeedsLargeImageChoice(prompt) =
            dialog.choose_image(source.path()).unwrap()
        else {
            panic!("12M pixels must trigger the Java choice")
        };
        assert_eq!(prompt.original.width, 4_000);
        assert_eq!(prompt.reduced.width, 3_266);
        assert_eq!(
            dialog
                .resolve_large_image_choice(LargeBackgroundImageChoice::Cancel)
                .unwrap(),
            BackgroundDialogImageOutcome::Cancelled
        );
        assert!(dialog.preview().is_none());
        assert!(!dialog.controller().can_go_next());
    }

    #[test]
    fn source_pins_copy_threshold_reduction_and_default_calibration_contract() {
        let source = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/swing/BackgroundImageWizardStepsPanel.java"
        ));
        for fragment in [
            "TemporaryURLContent.copyToTemporaryURLContent",
            "LARGE_IMAGE_PIXEL_COUNT_THRESHOLD = 10000000",
            "LARGE_IMAGE_MAX_PIXEL_COUNT = 8000000",
            "Math.sqrt((float)LARGE_IMAGE_MAX_PIXEL_COUNT",
            "readImage.getWidth() * 0.1f",
            "readImage.getWidth() * 0.9f",
            "<= 3",
            ">= 4",
            "keepHorizontalVertical",
            "mouseLocation.x - this.deltaXMousePressed",
            "mouseLocation.y - this.deltaYMousePressed",
            "controller.setOrigin(xOrigin, yOrigin)",
        ] {
            assert!(
                source.contains(fragment),
                "missing source fragment: {fragment}"
            );
        }

        let wizard_source = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/swing/WizardPane.java"
        ));
        for fragment in [
            "backOptionButton",
            "nextFinishOptionButton",
            "controller.goBackToPreviousStep()",
            "controller.goToNextStep()",
            "controller.finish()",
            "setOptions(new Object [] {this.backOptionButton, this.nextFinishOptionButton, cancelOption})",
        ] {
            assert!(
                wizard_source.contains(fragment),
                "missing wizard source fragment: {fragment}"
            );
        }

        let resources = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/swing/package.properties"
        ));
        for fragment in [
            "BackgroundImageWizardStepsPanel.imageChangeButton.text=Change image...",
            "BackgroundImageWizardStepsPanel.scaleDistanceLabel.text=Length of drawn line (%s):",
            "BackgroundImageWizardStepsPanel.xOriginLabel.text=X (%s):",
            "BackgroundImageWizardStepsPanel.yOriginLabel.text=Y (%s):",
            "WizardPane.backOptionButton.text=< Go back",
            "WizardPane.nextOptionButton.text=Continue >",
            "WizardPane.finishOptionButton.text=Finish",
        ] {
            assert!(
                resources.contains(fragment),
                "missing UI resource fragment: {fragment}"
            );
        }
    }
}
