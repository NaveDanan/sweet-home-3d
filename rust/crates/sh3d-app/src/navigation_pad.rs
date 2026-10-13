//! Look and motion of the 3D view's on-screen navigation pad.
//!
//! The pad is painted as part of the 3D scene, like a game HUD. It has no
//! backdrop: only the controls themselves are drawn, as light ink with a thin
//! dark halo and a soft drop shadow that keep them legible over bright and
//! dark scenes alike. Controls light up with an accent bloom when hovered,
//! snap in when pressed and emit a short ripple. The whole pad dims a little
//! while the pointer is elsewhere so it never competes with the scene.
//!
//! `ASh3dViewerHUD` paints the same design when the embedded Unreal renderer
//! is presenting, so keep the constants and timings of both in step.

use eframe::egui::{self, Color32, Pos2, Shape, Stroke, Vec2};

use crate::{NAVIGATION_SVG_SCALE, NavigationGlyph, navigation_path_points};

const GLYPH_COUNT: usize = NavigationGlyph::ALL.len();

/// Stroke width of the glyph ink, in artboard units.
const INK_WIDTH: f32 = 8.0;
/// Extra width of the dark halo that outlines the ink, in artboard units.
const HALO_WIDTH: f32 = 12.0;
/// Extra width of the outer bloom around hovered ink, in artboard units.
const BLOOM_WIDTH: f32 = 30.0;
/// Widest stroke drawn along the glyph artwork.
#[cfg(test)]
pub(crate) const WIDEST_GLYPH_STROKE: f32 = INK_WIDTH + BLOOM_WIDTH;
/// Offset of the ink's drop shadow, in artboard units.
const INK_SHADOW_OFFSET: f32 = 5.0;

const INK: [u8; 3] = [232, 238, 246];
const ACCENT: [u8; 3] = [86, 182, 255];
const PRESSED_INK: [u8; 3] = [255, 255, 255];

/// Seconds for the hover highlight to fade in and out.
const HOVER_IN_SECONDS: f32 = 0.09;
const HOVER_OUT_SECONDS: f32 = 0.22;
/// Seconds for a control to snap in on press and spring back on release.
const PRESS_IN_SECONDS: f32 = 0.045;
const PRESS_OUT_SECONDS: f32 = 0.18;
/// A press jumps at least this far immediately, so feedback is visible on the
/// very frame the button goes down.
const PRESS_ATTACK: f32 = 0.6;
/// Lifetime of the ripple a press emits.
const RIPPLE_SECONDS: f32 = 0.42;
/// Opacity of the whole pad while the pointer is elsewhere.
pub(crate) const IDLE_PRESENCE: f32 = 0.8;
const PRESENCE_IN_SECONDS: f32 = 0.12;
const PRESENCE_OUT_SECONDS: f32 = 0.6;
/// Longest frame gap a single step integrates, so a stalled frame doesn't
/// skip a whole transition.
const MAX_STEP_SECONDS: f64 = 0.1;

/// Animated state of the pad, advanced once per frame by [`Self::step`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NavigationPadMotion {
    hover: [f32; GLYPH_COUNT],
    press: [f32; GLYPH_COUNT],
    ripple: [f32; GLYPH_COUNT],
    held: [bool; GLYPH_COUNT],
    presence: f32,
    last_time: Option<f64>,
}

impl Default for NavigationPadMotion {
    fn default() -> Self {
        Self {
            hover: [0.0; GLYPH_COUNT],
            press: [0.0; GLYPH_COUNT],
            ripple: [1.0; GLYPH_COUNT],
            held: [false; GLYPH_COUNT],
            // The pad fades in the first time it appears.
            presence: 0.0,
            last_time: None,
        }
    }
}

impl NavigationPadMotion {
    /// Advances every transition to `now` and returns whether the pad is still
    /// animating, i.e. whether another frame is needed.
    pub(crate) fn step(
        &mut self,
        now: f64,
        hovered: Option<NavigationGlyph>,
        pressed: Option<NavigationGlyph>,
    ) -> bool {
        let dt = self
            .last_time
            .map_or(0.0, |last| (now - last).clamp(0.0, MAX_STEP_SECONDS) as f32);
        self.last_time = Some(now);
        let mut animating = false;
        for (glyph, _) in NavigationGlyph::ALL {
            let index = glyph as usize;
            let is_pressed = pressed == Some(glyph);
            let is_hot = is_pressed || hovered == Some(glyph);
            if is_pressed && !self.held[index] {
                self.press[index] = self.press[index].max(PRESS_ATTACK);
                self.hover[index] = self.hover[index].max(PRESS_ATTACK);
            }
            // A fresh press restarts the ripple on this very frame.
            self.ripple[index] = if is_pressed && !self.held[index] {
                0.0
            } else {
                (self.ripple[index] + dt / RIPPLE_SECONDS).min(1.0)
            };
            self.held[index] = is_pressed;
            let hover_target = f32::from(u8::from(is_hot));
            let press_target = f32::from(u8::from(is_pressed));
            self.hover[index] = approach(
                self.hover[index],
                hover_target,
                dt,
                HOVER_IN_SECONDS,
                HOVER_OUT_SECONDS,
            );
            self.press[index] = approach(
                self.press[index],
                press_target,
                dt,
                PRESS_IN_SECONDS,
                PRESS_OUT_SECONDS,
            );
            animating |= self.hover[index] != hover_target
                || self.press[index] != press_target
                || self.ripple[index] < 1.0;
        }
        let presence_target = if hovered.is_some() || pressed.is_some() {
            1.0
        } else {
            IDLE_PRESENCE
        };
        self.presence = approach(
            self.presence,
            presence_target,
            dt,
            PRESENCE_IN_SECONDS,
            PRESENCE_OUT_SECONDS,
        );
        animating || self.presence != presence_target
    }

    #[cfg(test)]
    pub(crate) fn presence(&self) -> f32 {
        self.presence
    }

    #[cfg(test)]
    pub(crate) fn glyph(&self, glyph: NavigationGlyph) -> (f32, f32, f32) {
        let index = glyph as usize;
        (self.hover[index], self.press[index], self.ripple[index])
    }
}

/// Moves `value` towards `target` at a constant rate that covers the full
/// `0..=1` range in `rise_seconds` going up and `fall_seconds` going down.
fn approach(value: f32, target: f32, dt: f32, rise_seconds: f32, fall_seconds: f32) -> f32 {
    if target > value {
        (value + dt / rise_seconds).min(target)
    } else {
        (value - dt / fall_seconds).max(target)
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let inverse = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inverse * inverse * inverse
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|channel| {
        (f32::from(a[channel]) + (f32::from(b[channel]) - f32::from(a[channel])) * t).round() as u8
    })
}

fn tint(rgb: [u8; 3], alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        rgb[0],
        rgb[1],
        rgb[2],
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// Paints the pad. `origin` is the top-left corner of the pad's 100-unit
/// layout box and `unit` its scale. The caller's painter should be clipped to
/// the 3D view, which crops the pad when the view is smaller than it.
pub(crate) fn paint(
    painter: &egui::Painter,
    origin: Pos2,
    unit: f32,
    motion: &NavigationPadMotion,
) {
    let scale = NAVIGATION_SVG_SCALE * unit;
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let fade = motion.presence.clamp(0.0, 1.0);
    if fade <= 0.0 {
        return;
    }
    for (glyph, _) in NavigationGlyph::ALL {
        paint_glyph(painter, glyph, origin, scale, motion, fade);
    }
}

fn paint_glyph(
    painter: &egui::Painter,
    glyph: NavigationGlyph,
    origin: Pos2,
    scale: f32,
    motion: &NavigationPadMotion,
    fade: f32,
) {
    let index = glyph as usize;
    let hover = ease_out_cubic(motion.hover[index]);
    let down = ease_out_cubic(motion.press[index]);
    let pivot = glyph.hit_shape().center();
    let size = 1.0 + 0.05 * hover - 0.12 * down;
    let at = |point: [f32; 2], offset: f32| {
        origin
            + Vec2::new(
                pivot[0] + (point[0] - pivot[0]) * size,
                pivot[1] + (point[1] - pivot[1]) * size + offset,
            ) * scale
    };
    let px = |width: f32| (width * scale).max(0.7);
    let ink = tint(
        mix(mix(INK, ACCENT, hover), PRESSED_INK, down),
        (0.90 + 0.10 * hover) * fade,
    );
    let halo = Color32::from_black_alpha((0.34 * fade * 255.0) as u8);
    let shadow = Color32::from_black_alpha(((0.38 - 0.22 * down) * fade * 255.0) as u8);
    let pivot_point = origin + Vec2::new(pivot[0], pivot[1]) * scale;
    let ink_width = px(INK_WIDTH);

    let loop_points = glyph
        .loop_art()
        .map(|(path, arrowhead)| (navigation_path_points(&path), arrowhead));
    let layer = |offset: f32, grow: f32, color: Color32, bloom: bool| {
        paint_glyph_ink(
            painter,
            glyph,
            &at,
            GlyphLayer {
                offset,
                ink_width,
                grow,
                color,
                bloom,
            },
            loop_points.as_ref(),
        );
    };

    // Bloom, then the halo and drop shadow, then the ink itself.
    if hover > 0.0 {
        layer(
            0.0,
            px(BLOOM_WIDTH),
            tint(ACCENT, 0.10 * hover * fade),
            true,
        );
        layer(0.0, px(14.0), tint(ACCENT, 0.22 * hover * fade), true);
    }
    layer(0.0, px(HALO_WIDTH), halo, false);
    layer(INK_SHADOW_OFFSET * (1.0 - 0.6 * down), 0.0, shadow, false);
    layer(0.0, 0.0, ink, false);

    // Ripple emitted by a press.
    let ripple = motion.ripple[index];
    if ripple < 1.0 {
        let spread = ease_out_cubic(ripple);
        let radius = match glyph {
            NavigationGlyph::Plus | NavigationGlyph::Minus => 16.0 + 26.0 * spread,
            _ => 30.0 + 44.0 * spread,
        };
        painter.circle_stroke(
            pivot_point,
            radius * scale,
            Stroke::new(
                px(5.0 * (1.0 - spread) + 0.5),
                tint(ACCENT, 0.7 * (1.0 - ripple) * fade),
            ),
        );
    }
}

/// A loop's flattened curve and its arrowhead, in artboard units.
type LoopArt = (Vec<[f32; 2]>, [[f32; 2]; 3]);

/// One layer of a glyph's artwork.
struct GlyphLayer {
    /// Downward offset, in artboard units.
    offset: f32,
    /// Stroke width of the glyph ink, in points.
    ink_width: f32,
    /// How much wider than the ink this layer reaches, in points.
    grow: f32,
    color: Color32,
    /// Bloom layers only stroke the outline; the others also fill the solid
    /// parts.
    bloom: bool,
}

/// Paints one layer of a glyph's artwork.
fn paint_glyph_ink(
    painter: &egui::Painter,
    glyph: NavigationGlyph,
    at: &dyn Fn([f32; 2], f32) -> Pos2,
    layer: GlyphLayer,
    loop_points: Option<&LoopArt>,
) {
    let GlyphLayer {
        offset,
        ink_width,
        grow,
        color,
        bloom,
    } = layer;
    if color.a() == 0 {
        return;
    }
    let line = Stroke::new(ink_width + grow, color);
    // A filled shape's outline rounds its tips off like the SVG's round joins.
    let filled = |points: Vec<Pos2>, outline: f32| {
        if bloom {
            painter.add(Shape::closed_line(points, line));
        } else {
            painter.add(Shape::convex_polygon(
                points,
                color,
                Stroke::new(ink_width * outline + grow, color),
            ));
        }
    };
    for bar in glyph.bars() {
        painter.line_segment([at(bar[0], offset), at(bar[1], offset)], line);
    }
    if let Some(triangle) = glyph.triangle() {
        filled(
            triangle.iter().map(|point| at(*point, offset)).collect(),
            0.5,
        );
    }
    if let Some((path, arrowhead)) = loop_points {
        let curve: Vec<Pos2> = path.iter().map(|point| at(*point, offset)).collect();
        painter.add(Shape::line(curve, line));
        filled(
            arrowhead.iter().map(|point| at(*point, offset)).collect(),
            0.55,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f64 = 1.0 / 60.0;

    fn settle(
        motion: &mut NavigationPadMotion,
        mut now: f64,
        hovered: Option<NavigationGlyph>,
        pressed: Option<NavigationGlyph>,
    ) -> f64 {
        for _ in 0..240 {
            now += FRAME;
            if !motion.step(now, hovered, pressed) {
                return now;
            }
        }
        panic!("the pad never stopped animating");
    }

    #[test]
    fn the_pad_fades_in_and_then_rests_dimmed() {
        let mut motion = NavigationPadMotion::default();
        assert!(
            motion.step(0.0, None, None),
            "the first frame starts the fade-in"
        );
        settle(&mut motion, 0.0, None, None);
        assert_eq!(motion.presence(), IDLE_PRESENCE);
    }

    #[test]
    fn hovering_brightens_the_pad_and_lights_the_control() {
        let mut motion = NavigationPadMotion::default();
        let now = settle(&mut motion, 0.0, None, None);
        let glyph = NavigationGlyph::TriangleUp;
        let now = settle(&mut motion, now, Some(glyph), None);
        assert_eq!(motion.presence(), 1.0);
        assert_eq!(motion.glyph(glyph), (1.0, 0.0, 1.0));
        assert_eq!(motion.glyph(NavigationGlyph::Plus).0, 0.0);

        settle(&mut motion, now, None, None);
        assert_eq!(motion.presence(), IDLE_PRESENCE);
        assert_eq!(motion.glyph(glyph).0, 0.0);
    }

    #[test]
    fn a_press_gives_feedback_on_the_same_frame_and_emits_a_ripple() {
        let mut motion = NavigationPadMotion::default();
        let now = settle(&mut motion, 0.0, None, None);
        let glyph = NavigationGlyph::LoopLeft;
        // No time passes, yet the press is already clearly visible.
        motion.step(now, Some(glyph), Some(glyph));
        let (hover, press, ripple) = motion.glyph(glyph);
        assert!(hover >= PRESS_ATTACK && press >= PRESS_ATTACK);
        assert_eq!(ripple, 0.0);

        let now = settle(&mut motion, now, Some(glyph), Some(glyph));
        assert_eq!(motion.glyph(glyph), (1.0, 1.0, 1.0));

        // Holding the button does not restart the ripple; a new press does.
        motion.step(now + FRAME, Some(glyph), Some(glyph));
        assert_eq!(motion.glyph(glyph).2, 1.0);
        let now = settle(&mut motion, now, Some(glyph), None);
        motion.step(now + FRAME, Some(glyph), Some(glyph));
        assert_eq!(motion.glyph(glyph).2, 0.0);
    }

    #[test]
    fn a_stalled_frame_does_not_skip_the_whole_transition() {
        let mut motion = NavigationPadMotion::default();
        let now = settle(&mut motion, 0.0, None, None);
        motion.step(now + 5.0, None, None);
        let glyph = NavigationGlyph::Minus;
        motion.step(now + 5.0 + 0.001, Some(glyph), None);
        assert!(motion.glyph(glyph).0 < 1.0);
    }
}
