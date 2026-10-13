//! Plan cursors, mirroring Java `PlanComponent.setCursor(CursorType)`.
//!
//! Java replaces the system cursor with bitmap cursors from
//! `swing/resources/cursors` while the pointer is over a selection indicator
//! (rotation, elevation, height, power, resize) or a selected item (move).
//! egui forwards these bitmaps to winit as real OS cursors; integrations that
//! can't show bitmap cursors fall back to the paired standard icon.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use eframe::egui::{self, CursorIcon, CustomCursorImage};
use sh3d_render::{PlanHandle, PlanHandleKind, PlanItemKind};

use crate::plan_handle_drag::cursor_for_handle;

/// Java `PlanView.CursorType` values that use a custom bitmap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum JavaPlanCursor {
    Rotation,
    Elevation,
    Height,
    Power,
    Resize,
    Move,
}

impl JavaPlanCursor {
    fn png(self) -> &'static [u8] {
        macro_rules! cursor_png {
            ($name:literal) => {
                include_bytes!(concat!(
                    "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/resources/cursors/",
                    $name,
                    "32x32.png"
                ))
            };
        }
        match self {
            Self::Rotation => cursor_png!("rotation"),
            Self::Elevation => cursor_png!("elevation"),
            Self::Height => cursor_png!("height"),
            Self::Power => cursor_png!("power"),
            Self::Resize => cursor_png!("resize"),
            Self::Move => cursor_png!("move"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlanCursor {
    pub(crate) java: Option<JavaPlanCursor>,
    pub(crate) icon: CursorIcon,
}

impl PlanCursor {
    pub(crate) const DEFAULT: Self = Self::icon(CursorIcon::Default);

    pub(crate) const fn icon(icon: CursorIcon) -> Self {
        Self { java: None, icon }
    }

    pub(crate) const fn java(java: JavaPlanCursor, fallback: CursorIcon) -> Self {
        Self {
            java: Some(java),
            icon: fallback,
        }
    }

    pub(crate) fn apply(self, ctx: &egui::Context) {
        let image = self
            .java
            .and_then(|java| cursor_image(java, ctx.pixels_per_point()));
        ctx.output_mut(|output| {
            output.cursor_icon = self.icon;
            output.cursor_image = image;
        });
    }
}

/// Clears a bitmap cursor left over from the previous frame; egui keeps
/// `cursor_image` sticky between frames.
pub(crate) fn reset_cursor_image(ctx: &egui::Context) {
    ctx.set_cursor_image(None);
}

/// Java's cursor for a selection indicator, following
/// `PlanController.SelectionState.moveMouse`.
pub(crate) fn java_cursor_for_handle(handle: &PlanHandle) -> JavaPlanCursor {
    match (handle.source.kind, handle.kind, handle.point_index) {
        // Dimension line offset
        (PlanItemKind::DimensionLine, PlanHandleKind::Resize, None) => JavaPlanCursor::Height,
        (PlanItemKind::DimensionLine, PlanHandleKind::ResizeHeight, _) => JavaPlanCursor::Resize,
        (
            _,
            PlanHandleKind::Rotate
            | PlanHandleKind::RotateText
            | PlanHandleKind::RotatePitch
            | PlanHandleKind::RotateRoll,
            _,
        ) => JavaPlanCursor::Rotation,
        (_, PlanHandleKind::Elevate, _) => JavaPlanCursor::Elevation,
        (_, PlanHandleKind::Resize | PlanHandleKind::MoveText, _) => JavaPlanCursor::Resize,
        (_, PlanHandleKind::ResizeHeight | PlanHandleKind::ArcExtent, _) => JavaPlanCursor::Height,
        (_, PlanHandleKind::ChangePower, _) => JavaPlanCursor::Power,
    }
}

pub(crate) fn plan_cursor_for_handle(handle: &PlanHandle) -> PlanCursor {
    let fallback = match (handle.source.kind, handle.kind, handle.point_index) {
        (PlanItemKind::Room | PlanItemKind::Furniture, PlanHandleKind::MoveText, _) => {
            CursorIcon::ResizeHorizontal
        }
        (PlanItemKind::DimensionLine, PlanHandleKind::Resize, None) => CursorIcon::ResizeVertical,
        _ => cursor_for_handle(handle),
    };
    PlanCursor::java(java_cursor_for_handle(handle), fallback)
}

/// Pixel size of a Java 32×32 cursor at the given UI scale.
fn cursor_size(pixels_per_point: f32) -> u16 {
    let scale = if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
        pixels_per_point
    } else {
        1.0
    };
    (32.0 * scale).round().clamp(16.0, 128.0) as u16
}

type CursorImageCache = HashMap<(JavaPlanCursor, u16), Option<CustomCursorImage>>;

fn cursor_image(java: JavaPlanCursor, pixels_per_point: f32) -> Option<CustomCursorImage> {
    static CACHE: OnceLock<Mutex<CursorImageCache>> = OnceLock::new();
    let size = cursor_size(pixels_per_point);
    let mut cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache
        .entry((java, size))
        .or_insert_with(|| decode_cursor(java.png(), size))
        .clone()
}

fn decode_cursor(png: &[u8], size: u16) -> Option<CustomCursorImage> {
    let image = image::load_from_memory(png).ok()?.into_rgba8();
    let (width, height) = image.dimensions();
    let target = u32::from(size);
    let image = if width == target && height == target {
        image
    } else {
        let filter = if target % width == 0 && target % height == 0 {
            image::imageops::FilterType::Nearest
        } else {
            image::imageops::FilterType::Triangle
        };
        image::imageops::resize(&image, target, target, filter)
    };
    // Java places the hot spot at the cursor center.
    let hotspot = (size / 2).min(size - 1);
    Some(CustomCursorImage {
        rgba: Arc::from(image.into_raw()),
        size: [size, size],
        hotspot: [hotspot, hotspot],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_render::{HandleHitShape, PlanLayer, PrimitiveSource};

    fn handle(item: PlanItemKind, kind: PlanHandleKind, point_index: Option<usize>) -> PlanHandle {
        PlanHandle {
            source: PrimitiveSource {
                kind: item,
                id: "item".into(),
            },
            kind,
            text_target: None,
            point_index,
            position_cm: glam::Vec2::ZERO,
            angle_radians: 0.0,
            hit_radius_cm: 5.0,
            hit_shape: HandleHitShape::Circle,
            layer: PlanLayer::FurnitureSelection,
        }
    }

    #[test]
    fn each_furniture_corner_uses_its_java_cursor() {
        use PlanHandleKind::*;
        for (kind, corner, expected) in [
            (Rotate, 0, JavaPlanCursor::Rotation),
            (Elevate, 1, JavaPlanCursor::Elevation),
            (Resize, 2, JavaPlanCursor::Resize),
            (ResizeHeight, 3, JavaPlanCursor::Height),
            (ChangePower, 3, JavaPlanCursor::Power),
            (RotatePitch, 3, JavaPlanCursor::Rotation),
            (RotateRoll, 3, JavaPlanCursor::Rotation),
        ] {
            let cursor =
                plan_cursor_for_handle(&handle(PlanItemKind::Furniture, kind, Some(corner)));
            assert_eq!(cursor.java, Some(expected), "{kind:?}");
        }
    }

    #[test]
    fn dimension_line_handles_follow_plan_controller_cursor_table() {
        let offset = handle(PlanItemKind::DimensionLine, PlanHandleKind::Resize, None);
        assert_eq!(java_cursor_for_handle(&offset), JavaPlanCursor::Height);
        let end = handle(PlanItemKind::DimensionLine, PlanHandleKind::Resize, Some(1));
        assert_eq!(java_cursor_for_handle(&end), JavaPlanCursor::Resize);
        let height = handle(
            PlanItemKind::DimensionLine,
            PlanHandleKind::ResizeHeight,
            None,
        );
        assert_eq!(java_cursor_for_handle(&height), JavaPlanCursor::Resize);
        let arc = handle(PlanItemKind::Wall, PlanHandleKind::ArcExtent, None);
        assert_eq!(java_cursor_for_handle(&arc), JavaPlanCursor::Height);
    }

    #[test]
    fn java_cursor_bitmaps_decode_with_centered_hot_spot() {
        for java in [
            JavaPlanCursor::Rotation,
            JavaPlanCursor::Elevation,
            JavaPlanCursor::Height,
            JavaPlanCursor::Power,
            JavaPlanCursor::Resize,
            JavaPlanCursor::Move,
        ] {
            for (pixels_per_point, size) in [(1.0, 32u16), (1.5, 48), (2.0, 64)] {
                let image = cursor_image(java, pixels_per_point).unwrap();
                assert_eq!(image.size, [size, size]);
                assert_eq!(image.hotspot, [size / 2, size / 2]);
                assert_eq!(image.rgba.len(), usize::from(size) * usize::from(size) * 4);
                assert!(image.rgba.chunks_exact(4).any(|pixel| pixel[3] > 0));
            }
            // Cached images keep their identity so egui-winit doesn't
            // re-upload the OS cursor every frame.
            assert!(Arc::ptr_eq(
                &cursor_image(java, 1.0).unwrap().rgba,
                &cursor_image(java, 1.0).unwrap().rgba
            ));
        }
    }
}
