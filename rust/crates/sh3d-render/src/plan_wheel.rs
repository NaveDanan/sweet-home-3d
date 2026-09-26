//! Mouse-wheel scrolling and Ctrl+wheel zoom for the plan view.
//!
//! Mirrors the `MouseWheelListener` installed on `PlanComponent`
//! (`swing/PlanComponent.java` lines ~1359-1396):
//!
//! ```java
//! addMouseWheelListener(new MouseWheelListener() {
//!   public void mouseWheelMoved(MouseWheelEvent ev) {
//!     if (ev.getModifiers() == getToolkit().getMenuShortcutKeyMask()) {
//!       // ... zoom about the pointer, see below ...
//!     } else if (getMouseWheelListeners().length == 1) {
//!       getParent().dispatchEvent(...); // default JScrollPane scrolling
//!     }
//!   }
//! });
//! ```
//!
//! On Windows/Linux `getMenuShortcutKeyMask()` is `CTRL_MASK`, and because
//! `ev.getModifiers()` is compared with strict equality, the zoom shortcut
//! fires only when **Ctrl is the sole modifier held** (Ctrl+Shift or
//! Ctrl+Alt fall through to plain scrolling instead). When the event falls
//! through, `JScrollPane`'s default `MouseWheelListener`
//! (`javax.swing.plaf.basic.BasicScrollPaneUI`) scrolls the vertical
//! scrollbar, or the horizontal one when `Shift` is held.
//! `BasicScrollPaneUI` applies `MouseWheelEvent.getUnitsToScroll()` unit
//! increments; with the Windows default scroll amount of 3, one wheel notch
//! applies `PlanComponent.getScrollableUnitIncrement` three times
//! (`swing/PlanComponent.java` lines ~6311-6317):
//!
//! ```java
//! public int getScrollableUnitIncrement(Rectangle visibleRect, int orientation, int direction) {
//!   if (orientation == SwingConstants.HORIZONTAL) {
//!     return visibleRect.width / 10;
//!   } else { // SwingConstants.VERTICAL
//!     return visibleRect.height / 10;
//!   }
//! }
//! ```
//!
//! The zoom branch reads (`swing/PlanComponent.java` lines ~1359-1396):
//!
//! ```java
//! float oldScale = getScale();
//! controller.zoom((float)(ev.getWheelRotation() < 0
//!     ? Math.pow(1.05, -ev.getWheelRotation())
//!     : Math.pow(0.95, ev.getWheelRotation())));
//! if (getScale() != oldScale && getParent() instanceof JViewport) {
//!   ((JViewport)getParent()).setViewPosition(new Point());
//!   moveView(mouseX - convertXPixelToModel(deltaX), mouseY - convertYPixelToModel(deltaY));
//! }
//! ```
//!
//! `PlanController.zoom` multiplies the current scale by that factor and
//! clamps it to `[PlanController.getMinimumScale(), getMaximumScale()]`
//! (`viewcontroller/PlanController.java` lines ~2277-2286), i.e.
//! `[0.01, 10]`, exactly the bounds already used by
//! `crates/sh3d-app/src/main.rs::zoom_plan`'s `.clamp(0.01, 10.0)`. Resetting
//! the viewport position to `(0, 0)` and then calling `moveView` re-anchors
//! the scroll so that the model point under the pointer stays under the
//! pointer after the rescale. `zoom_plan` already implements this same
//! "keep a pixel anchor fixed across a scale change" algebra for the case
//! where the anchor is the canvas center (`old_view + half_view`, scaled by
//! `new_scale / old_scale`, minus `half_view` again); [`zoom_about_pointer`]
//! below generalises that formula to an arbitrary anchor pixel (the mouse
//! position), which is exactly what the Java code does by using
//! `deltaX`/`deltaY` (the pointer's offset from the viewport's pixel origin)
//! instead of half the viewport size.

use glam::Vec2;

/// Minimum plan scale, matches `PlanController.getMinimumScale()`.
pub const MIN_SCALE: f32 = 0.01;

/// Maximum plan scale, matches `PlanController.getMaximumScale()`.
pub const MAX_SCALE: f32 = 10.0;

/// Approximate number of screen points a wheel produces per physical notch
/// when egui reports [`WheelDeltaUnit::Point`] (precision/trackpad
/// scrolling, or a raw pixel delta). AWT/Swing's `MouseWheelEvent` always
/// reports whole notches as an `int`
/// (`ev.getWheelRotation()`/`ev.getUnitsToScroll()`), so there is no Java
/// source of truth for this constant: it exists purely so the UI layer can
/// convert egui's continuous pixel deltas into the same "notches" unit that
/// [`wheel_zoom_factor`] and [`scroll_delta_px`] expect, while still
/// reproducing Java's behaviour exactly for a delta that is a whole
/// multiple of a notch.
pub const POINTS_PER_WHEEL_NOTCH: f32 = 40.0;

const SWING_UNITS_PER_WHEEL_NOTCH: f32 = 3.0;

/// The unit a raw wheel/scroll delta is expressed in, before it is
/// converted to "notches" (the unit `ev.getWheelRotation()` uses in Java).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelDeltaUnit {
    /// One unit is one physical wheel notch, e.g. egui's
    /// `MouseWheelUnit::Line`, or an integer AWT `getWheelRotation()` value.
    Notch,
    /// Raw screen points/pixels, e.g. egui's `MouseWheelUnit::Point`
    /// produced by smooth/precision wheels and trackpads.
    Point,
}

/// Converts a raw wheel/scroll delta into "notches" (the unit used by
/// [`wheel_zoom_factor`] and [`scroll_delta_px`]). A `Notch` delta passes
/// through unchanged so integer input reproduces Java's behaviour exactly;
/// a `Point` delta is divided by [`POINTS_PER_WHEEL_NOTCH`] so
/// high-resolution/pixel deltas interpolate smoothly between notches.
pub fn notches_from_wheel_delta(delta: f32, unit: WheelDeltaUnit) -> f32 {
    match unit {
        WheelDeltaUnit::Notch => delta,
        WheelDeltaUnit::Point => delta / POINTS_PER_WHEEL_NOTCH,
    }
}

/// Modifier keys held during a wheel event, matching the AWT modifier bits
/// `PlanComponent.mouseWheelMoved` inspects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WheelModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

impl WheelModifiers {
    pub fn new(ctrl: bool, shift: bool, alt: bool, meta: bool) -> Self {
        Self {
            ctrl,
            shift,
            alt,
            meta,
        }
    }

    /// Whether this wheel event matches the platform's menu-shortcut key
    /// exactly (`ev.getModifiers() == getToolkit().getMenuShortcutKeyMask()`
    /// on Windows/Linux, i.e. Ctrl held and *no other* modifier). Ctrl+Shift
    /// or Ctrl+Alt do **not** trigger zoom in Java, since the comparison is
    /// strict equality against the single `CTRL_MASK` bit.
    pub fn is_zoom_shortcut(self) -> bool {
        self.ctrl && !self.shift && !self.alt && !self.meta
    }
}

/// The zoom factor Java applies for a given (possibly fractional, possibly
/// multi-notch) wheel rotation, per `PlanComponent.mouseWheelMoved`:
/// `pow(1.05, -rotation)` when `rotation < 0` (wheel toward the user, i.e.
/// zoom in), otherwise `pow(0.95, rotation)` (wheel away from the user,
/// zoom out; `rotation == 0` yields exactly `1.0` either way). Using
/// Computing in `f64` before casting to `f32` matches Java's `Math.pow`
/// conversion for integer inputs while interpolating smoothly for
/// fractional ones, which is what lets
/// [`notches_from_wheel_delta`]'s `Point` case behave sensibly.
pub fn wheel_zoom_factor(wheel_rotation: f32) -> f32 {
    if wheel_rotation < 0.0 {
        1.05f64.powf(f64::from(-wheel_rotation)) as f32
    } else {
        0.95f64.powf(f64::from(wheel_rotation)) as f32
    }
}

/// Result of a wheel-zoom computation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WheelZoomResult {
    /// The new plan scale, clamped to `[MIN_SCALE, MAX_SCALE]`.
    pub scale: f32,
    /// The new viewport origin, in the same pixel units as the
    /// `PlanViewportX`/`PlanViewportY` visual properties (i.e. the
    /// top-left of the visible canvas within the full scaled plan
    /// content), clamped so it never goes negative.
    pub viewport_origin_px: Vec2,
    /// Whether the scale actually changed. When `false`, Java leaves the
    /// viewport untouched (`if (getScale() != oldScale ...)`), so
    /// `viewport_origin_px` is returned unchanged from the input.
    pub changed: bool,
}

/// Applies an explicit zoom `factor` to `current_scale` and, if the
/// (clamped) scale actually changes, re-anchors `viewport_origin_px` so the
/// model point under `pointer_px` (the pointer's pixel offset from the
/// canvas/viewport top-left) remains under the pointer.
///
/// This generalises `crates/sh3d-app/src/main.rs::zoom_plan`'s formula
/// (which anchors on the canvas center, i.e. `pointer_px == canvas_size /
/// 2.0`) to an arbitrary anchor pixel, exactly like the Java
/// `mouseX`/`mouseY` + `deltaX`/`deltaY` + `moveView` dance does for the
/// mouse position instead of the viewport center.
pub fn zoom_about_pointer_with_factor(
    factor: f32,
    current_scale: f32,
    viewport_origin_px: Vec2,
    pointer_px: Vec2,
) -> WheelZoomResult {
    let old_scale = current_scale.clamp(MIN_SCALE, MAX_SCALE);
    let new_scale = (old_scale * factor).clamp(MIN_SCALE, MAX_SCALE);
    if new_scale == old_scale {
        return WheelZoomResult {
            scale: old_scale,
            viewport_origin_px,
            changed: false,
        };
    }
    let new_view =
        ((viewport_origin_px + pointer_px) * (new_scale / old_scale) - pointer_px).max(Vec2::ZERO);
    WheelZoomResult {
        scale: new_scale,
        viewport_origin_px: new_view,
        changed: true,
    }
}

/// Convenience wrapper over [`zoom_about_pointer_with_factor`] that derives
/// the factor from a raw (possibly fractional/multi-notch) wheel rotation
/// via [`wheel_zoom_factor`], reproducing
/// `PlanComponent.mouseWheelMoved`'s Ctrl+wheel branch.
pub fn zoom_about_pointer(
    wheel_rotation: f32,
    current_scale: f32,
    viewport_origin_px: Vec2,
    pointer_px: Vec2,
) -> WheelZoomResult {
    zoom_about_pointer_with_factor(
        wheel_zoom_factor(wheel_rotation),
        current_scale,
        viewport_origin_px,
        pointer_px,
    )
}

/// The scroll translation (in `PlanViewportX`/`PlanViewportY` pixel units)
/// produced by a plain (non-Ctrl) wheel event, per
/// `PlanComponent.getScrollableUnitIncrement` (`visibleRect` dimension /
/// 10 pixels per unit) and `JScrollPane`'s default wheel handling. Swing
/// uses `getUnitsToScroll()`, which is the wheel rotation times the default
/// Windows scroll amount of three units per notch. The vertical scrollbar
/// is used unless `shift` is held, in which case Swing uses the horizontal
/// one. Positive `wheel_rotation` (wheel rotated away from the user,
/// matching AWT's `getWheelRotation() > 0`) scrolls the view down/right,
/// increasing the viewport origin, mirroring `JScrollBar`'s value
/// increasing in that direction.
pub fn scroll_delta_px(wheel_rotation: f32, viewport_size_px: Vec2, shift: bool) -> Vec2 {
    if shift {
        let increment = viewport_size_px.x / 10.0;
        Vec2::new(
            wheel_rotation * SWING_UNITS_PER_WHEEL_NOTCH * increment,
            0.0,
        )
    } else {
        let increment = viewport_size_px.y / 10.0;
        Vec2::new(
            0.0,
            wheel_rotation * SWING_UNITS_PER_WHEEL_NOTCH * increment,
        )
    }
}

/// Applies [`scroll_delta_px`] to `viewport_origin_px`, clamping the result
/// so it never goes negative (matching `JScrollBar`'s minimum value of
/// `0`). Callers that also know the plan's content bounds should further
/// clamp the result against the maximum scrollable extent themselves
/// (as `crates/sh3d-app/src/main.rs` already does elsewhere for panning),
/// since this pure module has no notion of plan content bounds.
pub fn scroll_plan(
    wheel_rotation: f32,
    shift: bool,
    viewport_origin_px: Vec2,
    viewport_size_px: Vec2,
) -> Vec2 {
    (viewport_origin_px + scroll_delta_px(wheel_rotation, viewport_size_px, shift)).max(Vec2::ZERO)
}

/// The effect a plan-view wheel event should have: either a zoom (Ctrl held
/// alone) or a scroll (otherwise), mirroring the branch taken by
/// `PlanComponent.mouseWheelMoved`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlanWheelAction {
    /// Ctrl+wheel: rescale the plan and re-anchor the viewport so the point
    /// under the pointer stays fixed.
    Zoom {
        scale: f32,
        viewport_origin_px: Vec2,
    },
    /// Plain or Shift+wheel: scroll the plan without changing scale.
    Scroll { viewport_origin_px: Vec2 },
}

/// Top-level entry point mirroring `PlanComponent.mouseWheelMoved` as a
/// whole: dispatches to [`zoom_about_pointer`] when `modifiers` is the
/// Ctrl-only zoom shortcut, otherwise to [`scroll_plan`] (vertical, or
/// horizontal when `shift` is held).
///
/// `wheel_rotation` should already be expressed in "notches"; use
/// [`notches_from_wheel_delta`] first to convert a raw egui scroll delta.
pub fn plan_wheel_action(
    wheel_rotation: f32,
    modifiers: WheelModifiers,
    pointer_px: Vec2,
    current_scale: f32,
    viewport_origin_px: Vec2,
    viewport_size_px: Vec2,
) -> PlanWheelAction {
    if modifiers.is_zoom_shortcut() {
        let result = zoom_about_pointer(
            wheel_rotation,
            current_scale,
            viewport_origin_px,
            pointer_px,
        );
        PlanWheelAction::Zoom {
            scale: result.scale,
            viewport_origin_px: result.viewport_origin_px,
        }
    } else {
        let viewport_origin_px = scroll_plan(
            wheel_rotation,
            modifiers.shift,
            viewport_origin_px,
            viewport_size_px,
        );
        PlanWheelAction::Scroll { viewport_origin_px }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: Vec2, b: Vec2) {
        assert!(
            (a - b).length() < 1e-4,
            "expected {b:?}, got {a:?} (diff {})",
            (a - b).length()
        );
    }

    #[test]
    fn wheel_zoom_factor_matches_java_formula_for_single_notches() {
        // Math.pow(1.05, -(-1)) = 1.05
        assert!((wheel_zoom_factor(-1.0) - 1.05).abs() < 1e-6);
        // Math.pow(0.95, 1) = 0.95
        assert!((wheel_zoom_factor(1.0) - 0.95).abs() < 1e-6);
        // Math.pow(0.95, 0) = 1.0
        assert_eq!(wheel_zoom_factor(0.0), 1.0);
    }

    #[test]
    fn wheel_zoom_factor_matches_java_formula_for_multi_notch_rotations() {
        // Math.pow(1.05, 3)
        let expected_in = 1.05f64.powi(3) as f32;
        assert!((wheel_zoom_factor(-3.0) - expected_in).abs() < 1e-5);
        // Math.pow(0.95, 4)
        let expected_out = 0.95f64.powi(4) as f32;
        assert!((wheel_zoom_factor(4.0) - expected_out).abs() < 1e-5);
    }

    #[test]
    fn zoom_about_pointer_reduces_to_zoom_plan_when_anchored_at_canvas_center() {
        // Same scenario as
        // `sh3d-app`'s `plan_zoom_uses_java_factor_and_preserves_the_view_center`
        // test: canvas 900x500, viewport (100, 200), scale 1.0 -> 1.5.
        let canvas_size = Vec2::new(900.0, 500.0);
        let viewport_origin = Vec2::new(100.0, 200.0);
        let center = canvas_size * 0.5;

        let result = zoom_about_pointer_with_factor(1.5, 1.0, viewport_origin, center);

        assert_eq!(result.scale, 1.5);
        assert!(result.changed);
        approx_eq(result.viewport_origin_px, Vec2::new(375.0, 425.0));
    }

    #[test]
    fn zoom_about_pointer_off_centre_zoom_in_keeps_cursor_point_fixed() {
        let viewport_origin = Vec2::new(50.0, 30.0);
        let pointer = Vec2::new(120.0, 40.0);

        let result = zoom_about_pointer(-1.0, 1.0, viewport_origin, pointer);

        assert!((result.scale - 1.05).abs() < 1e-6);
        // Java converts 170 px at scale 1 and 120 px at scale 1.05 to model
        // coordinates, then converts their difference back at scale 1.05:
        // (170 - 120 / 1.05) * 1.05 = 58.5. Y is (70 - 40 / 1.05) * 1.05.
        approx_eq(result.viewport_origin_px, Vec2::new(58.5, 33.5));
    }

    #[test]
    fn zoom_about_pointer_off_centre_zoom_out_keeps_cursor_point_fixed() {
        let viewport_origin = Vec2::new(400.0, 260.0);
        let pointer = Vec2::new(75.0, 210.0);

        let result = zoom_about_pointer(1.0, 2.0, viewport_origin, pointer);

        assert!((result.scale - 1.9).abs() < 1e-6);
        // Java's X move is (475 / 2 - 75 / 1.9) * 1.9 = 376.25;
        // Y is (470 / 2 - 210 / 1.9) * 1.9 = 236.5.
        approx_eq(result.viewport_origin_px, Vec2::new(376.25, 236.5));
    }

    #[test]
    fn zoom_about_pointer_multi_notch_rotation_compounds_like_java() {
        let viewport_origin = Vec2::new(200.0, 150.0);
        let pointer = Vec2::new(10.0, 300.0);

        let zoom_in = zoom_about_pointer(-3.0, 1.0, viewport_origin, pointer);
        assert!((zoom_in.scale - 1.157625).abs() < 1e-5);
        // New scale is 1.05^3 = 1.157625. Java moves X by
        // (210 - 10 / 1.157625) * 1.157625 = 233.10125 px, and Y by
        // (450 - 300 / 1.157625) * 1.157625 = 220.93125 px.
        approx_eq(zoom_in.viewport_origin_px, Vec2::new(233.10125, 220.93125));

        let zoom_out = zoom_about_pointer(4.0, 1.0, viewport_origin, pointer);
        assert!((zoom_out.scale - 0.81450625).abs() < 1e-6);
        approx_eq(zoom_out.viewport_origin_px, Vec2::new(161.04631, 66.52781));
    }

    #[test]
    fn zoom_clamps_at_maximum_scale() {
        let viewport_origin = Vec2::new(30.0, 30.0);
        let pointer = Vec2::new(50.0, 50.0);
        let result = zoom_about_pointer(-2.0, 9.5, viewport_origin, pointer);
        assert_eq!(result.scale, MAX_SCALE);
        assert!(result.changed);
        // The requested 9.5 * 1.05^2 is clamped to 10. Java then moves
        // each axis by (80 / 9.5 - 50 / 10) * 10 = 34.210526 px.
        approx_eq(result.viewport_origin_px, Vec2::new(34.210526, 34.210526));
    }

    #[test]
    fn zoom_clamps_at_minimum_scale() {
        let viewport_origin = Vec2::new(100.0, 80.0);
        let pointer = Vec2::new(20.0, 10.0);
        let result = zoom_about_pointer(14.0, 0.02, viewport_origin, pointer);
        assert_eq!(result.scale, MIN_SCALE);
        assert!(result.changed);
        // The requested 0.02 * 0.95^14 is clamped to 0.01. Java's moves are
        // (120 / 0.02 - 20 / 0.01) * 0.01 = 40 and
        // (90 / 0.02 - 10 / 0.01) * 0.01 = 35.
        approx_eq(result.viewport_origin_px, Vec2::new(40.0, 35.0));
    }

    #[test]
    fn zoom_is_a_no_op_when_scale_is_already_clamped() {
        let viewport_origin = Vec2::new(123.0, 456.0);
        let pointer = Vec2::new(10.0, 10.0);

        // Already at the minimum and trying to zoom out further: Java's
        // `if (getScale() != oldScale ...)` guard means the viewport must
        // stay untouched.
        let result = zoom_about_pointer_with_factor(0.5, MIN_SCALE, viewport_origin, pointer);
        assert_eq!(result.scale, MIN_SCALE);
        assert!(!result.changed);
        assert_eq!(result.viewport_origin_px, viewport_origin);

        // Already at the maximum and trying to zoom in further.
        let result = zoom_about_pointer_with_factor(2.0, MAX_SCALE, viewport_origin, pointer);
        assert_eq!(result.scale, MAX_SCALE);
        assert!(!result.changed);
        assert_eq!(result.viewport_origin_px, viewport_origin);
    }

    #[test]
    fn plain_wheel_scrolls_vertically_by_three_unit_increments_per_notch() {
        let viewport_size = Vec2::new(900.0, 500.0);
        let delta = scroll_delta_px(1.0, viewport_size, false);
        assert_eq!(delta, Vec2::new(0.0, 150.0)); // 3 * (500 / 10)

        let delta = scroll_delta_px(2.0, viewport_size, false);
        assert_eq!(delta, Vec2::new(0.0, 300.0)); // 6 * (500 / 10)

        let origin = scroll_plan(2.0, false, Vec2::new(50.0, 60.0), viewport_size);
        assert_eq!(origin, Vec2::new(50.0, 360.0));
    }

    #[test]
    fn shift_wheel_scrolls_horizontally_by_three_unit_increments_per_notch() {
        let viewport_size = Vec2::new(900.0, 500.0);
        let delta = scroll_delta_px(1.0, viewport_size, true);
        assert_eq!(delta, Vec2::new(270.0, 0.0)); // 3 * (900 / 10)

        let delta = scroll_delta_px(-3.0, viewport_size, true);
        assert_eq!(delta, Vec2::new(-810.0, 0.0)); // -9 * (900 / 10)

        let origin = scroll_plan(-3.0, true, Vec2::new(1_000.0, 60.0), viewport_size);
        assert_eq!(origin, Vec2::new(190.0, 60.0));
    }

    #[test]
    fn scroll_clamps_viewport_origin_to_zero() {
        let viewport_size = Vec2::new(900.0, 500.0);
        // Vertical (non-shift) scroll only clamps the Y axis; X is untouched.
        let origin = scroll_plan(-5.0, false, Vec2::new(10.0, 10.0), viewport_size);
        assert_eq!(origin, Vec2::new(10.0, 0.0));

        // Horizontal (shift) scroll only clamps the X axis; Y is untouched.
        let origin = scroll_plan(-5.0, true, Vec2::new(10.0, 10.0), viewport_size);
        assert_eq!(origin, Vec2::new(0.0, 10.0));
    }

    #[test]
    fn notches_from_wheel_delta_passes_notch_units_through_unchanged() {
        assert_eq!(notches_from_wheel_delta(2.0, WheelDeltaUnit::Notch), 2.0);
        assert_eq!(notches_from_wheel_delta(-1.0, WheelDeltaUnit::Notch), -1.0);
    }

    #[test]
    fn notches_from_wheel_delta_converts_point_units_and_matches_integer_notches_exactly() {
        let one_notch_worth_of_points = POINTS_PER_WHEEL_NOTCH;
        assert_eq!(
            notches_from_wheel_delta(one_notch_worth_of_points, WheelDeltaUnit::Point),
            1.0
        );
        assert_eq!(
            notches_from_wheel_delta(-2.0 * POINTS_PER_WHEEL_NOTCH, WheelDeltaUnit::Point),
            -2.0
        );

        // Fractional/high-resolution point deltas interpolate smoothly
        // rather than snapping, and zooming with the resulting notch value
        // produces a factor strictly between "no zoom" and "one notch".
        let half_notch =
            notches_from_wheel_delta(POINTS_PER_WHEEL_NOTCH / 2.0, WheelDeltaUnit::Point);
        assert!((half_notch - 0.5).abs() < 1e-6);
        let factor = wheel_zoom_factor(-half_notch);
        assert!(factor > 1.0 && factor < wheel_zoom_factor(-1.0));
    }

    #[test]
    fn fractional_wheel_rotation_zooms_by_a_smoothly_interpolated_factor() {
        let viewport_origin = Vec2::new(80.0, 40.0);
        let pointer = Vec2::new(20.0, 20.0);

        let quarter = zoom_about_pointer(-0.25, 1.0, viewport_origin, pointer);
        let full = zoom_about_pointer(-1.0, 1.0, viewport_origin, pointer);
        assert!(quarter.scale > 1.0);
        assert!(quarter.scale < full.scale);
        assert!((quarter.scale - 1.05f32.powf(0.25)).abs() < 1e-6);
    }

    #[test]
    fn is_zoom_shortcut_requires_ctrl_alone() {
        assert!(WheelModifiers::new(true, false, false, false).is_zoom_shortcut());
        assert!(!WheelModifiers::new(true, true, false, false).is_zoom_shortcut());
        assert!(!WheelModifiers::new(true, false, true, false).is_zoom_shortcut());
        assert!(!WheelModifiers::new(false, false, false, false).is_zoom_shortcut());
        assert!(!WheelModifiers::new(false, true, false, false).is_zoom_shortcut());
    }

    #[test]
    fn plan_wheel_action_dispatches_to_zoom_for_ctrl_only() {
        let viewport_origin = Vec2::new(100.0, 200.0);
        let viewport_size = Vec2::new(900.0, 500.0);
        let pointer = viewport_size * 0.5;

        let action = plan_wheel_action(
            -1.0,
            WheelModifiers::new(true, false, false, false),
            pointer,
            1.0,
            viewport_origin,
            viewport_size,
        );
        match action {
            PlanWheelAction::Zoom {
                scale,
                viewport_origin_px,
            } => {
                assert!((scale - 1.05).abs() < 1e-6);
                assert_ne!(viewport_origin_px, viewport_origin);
            }
            PlanWheelAction::Scroll { .. } => panic!("expected a zoom action"),
        }
    }

    #[test]
    fn plan_wheel_action_dispatches_to_scroll_for_plain_and_shift_wheel() {
        let viewport_origin = Vec2::new(100.0, 200.0);
        let viewport_size = Vec2::new(900.0, 500.0);
        let pointer = Vec2::new(10.0, 10.0);

        let action = plan_wheel_action(
            2.0,
            WheelModifiers::default(),
            pointer,
            1.0,
            viewport_origin,
            viewport_size,
        );
        assert_eq!(
            action,
            PlanWheelAction::Scroll {
                viewport_origin_px: Vec2::new(100.0, 500.0)
            }
        );

        let action = plan_wheel_action(
            2.0,
            WheelModifiers::new(false, true, false, false),
            pointer,
            1.0,
            viewport_origin,
            viewport_size,
        );
        assert_eq!(
            action,
            PlanWheelAction::Scroll {
                viewport_origin_px: Vec2::new(640.0, 200.0)
            }
        );
    }

    #[test]
    fn plan_wheel_action_treats_ctrl_shift_as_scroll_not_zoom() {
        // Because the Java equality check requires *only* Ctrl, Ctrl+Shift
        // falls through to the default scrollbar handling, which then
        // scrolls horizontally because Shift is held.
        let viewport_origin = Vec2::new(100.0, 200.0);
        let viewport_size = Vec2::new(900.0, 500.0);
        let pointer = Vec2::new(10.0, 10.0);

        let action = plan_wheel_action(
            2.0,
            WheelModifiers::new(true, true, false, false),
            pointer,
            1.0,
            viewport_origin,
            viewport_size,
        );
        assert_eq!(
            action,
            PlanWheelAction::Scroll {
                viewport_origin_px: Vec2::new(640.0, 200.0)
            }
        );
    }
}
