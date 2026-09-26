//! Deterministic, screen-space projection of Java `PlanRulerComponent`.

use glam::Vec2;

use crate::plan_display_list::grouped_integer;
use crate::{
    GridSpec, JAVA_WINDOWS_RESOLUTION_SCALE, JAVA_WINDOWS_UI_FONT_SIZE_PX, LengthUnitSystem,
    ModelRect, PlanFontMetricsProvider, PlanFontRequest, PlanTextLayout, TextAlign,
    WINDOWS_TAHOMA_FONT_METRICS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanRulerOrientation {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanRulerOptions {
    /// Unpadded visible plan bounds. Java internally extends only the minimum
    /// edge by one physical layout pixel before choosing the first tick.
    pub visible_bounds_cm: ModelRect,
    /// Java's stored `PlanComponent.getScale()` (not multiplied by HiDPI).
    pub decision_pixels_per_centimeter: f32,
    /// `SwingTools.getResolutionScale()`. Geometry uses stored scale times this
    /// value, while grid-step decisions use the stored scale alone.
    pub resolution_scale: f32,
    pub length_unit: LengthUnitSystem,
    pub orientation: PlanRulerOrientation,
    pub left_to_right: bool,
    /// `None` uses `FontMetrics.getAscent() + 6`, exactly as preferred size.
    pub cross_size_px: Option<f32>,
}

impl PlanRulerOptions {
    pub fn windows_tahoma_11(
        visible_bounds_cm: ModelRect,
        decision_pixels_per_centimeter: f32,
        length_unit: LengthUnitSystem,
        orientation: PlanRulerOrientation,
    ) -> Self {
        Self {
            visible_bounds_cm,
            decision_pixels_per_centimeter,
            resolution_scale: JAVA_WINDOWS_RESOLUTION_SCALE,
            length_unit,
            orientation,
            left_to_right: true,
            cross_size_px: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlanRulerPrimitive {
    Line {
        from_px: Vec2,
        to_px: Vec2,
        width_px: f32,
    },
    Text {
        baseline_px: Vec2,
        angle_radians: f32,
        value: String,
        layout_px: PlanTextLayout,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanRulerDisplayList {
    pub cross_size_px: f32,
    pub grid: GridSpec,
    primitives: Vec<PlanRulerPrimitive>,
}

impl PlanRulerDisplayList {
    pub fn from_options(options: PlanRulerOptions) -> Self {
        Self::from_options_with_metrics(options, &WINDOWS_TAHOMA_FONT_METRICS)
    }

    pub fn from_options_with_metrics(
        options: PlanRulerOptions,
        metrics_provider: &dyn PlanFontMetricsProvider,
    ) -> Self {
        assert!(options.decision_pixels_per_centimeter.is_finite());
        assert!(options.decision_pixels_per_centimeter > 0.0);
        assert!(options.resolution_scale.is_finite() && options.resolution_scale > 0.0);
        let request = PlanFontRequest {
            family: Some("Tahoma".to_owned()),
            size: JAVA_WINDOWS_UI_FONT_SIZE_PX,
            bold: false,
            italic: false,
        };
        let font_metrics = metrics_provider.line_metrics(&request);
        let cross_size_px = options.cross_size_px.unwrap_or(font_metrics.ascent + 6.0);
        assert!(cross_size_px.is_finite() && cross_size_px > 0.0);
        let grid = GridSpec::for_scale(options.decision_pixels_per_centimeter, options.length_unit);
        let mut list = Self {
            cross_size_px,
            grid,
            primitives: Vec::new(),
        };
        list.project(options, &request, metrics_provider);
        list
    }

    pub fn primitives(&self) -> &[PlanRulerPrimitive] {
        &self.primitives
    }

    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"SH3D-PLAN-RULER\0\x01");
        push_f32(&mut bytes, self.cross_size_px);
        push_f32(&mut bytes, self.grid.minor_step_cm);
        push_f32(&mut bytes, self.grid.major_step_cm);
        bytes.extend_from_slice(&(self.primitives.len() as u32).to_le_bytes());
        for primitive in &self.primitives {
            match primitive {
                PlanRulerPrimitive::Line {
                    from_px,
                    to_px,
                    width_px,
                } => {
                    bytes.push(0);
                    push_vec2(&mut bytes, *from_px);
                    push_vec2(&mut bytes, *to_px);
                    push_f32(&mut bytes, *width_px);
                }
                PlanRulerPrimitive::Text {
                    baseline_px,
                    angle_radians,
                    value,
                    layout_px,
                } => {
                    bytes.push(1);
                    push_vec2(&mut bytes, *baseline_px);
                    push_f32(&mut bytes, *angle_radians);
                    push_string(&mut bytes, value);
                    push_layout(&mut bytes, layout_px);
                }
            }
        }
        bytes
    }

    pub fn canonical_hash64(&self) -> u64 {
        self.canonical_bytes()
            .iter()
            .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
            })
    }

    fn project(
        &mut self,
        options: PlanRulerOptions,
        font_request: &PlanFontRequest,
        metrics_provider: &dyn PlanFontMetricsProvider,
    ) {
        let layout_scale = options.decision_pixels_per_centimeter * options.resolution_scale;
        let visible_min = match options.orientation {
            PlanRulerOrientation::Horizontal => options.visible_bounds_cm.min.x,
            PlanRulerOrientation::Vertical => options.visible_bounds_cm.min.y,
        };
        let visible_max = match options.orientation {
            PlanRulerOrientation::Horizontal => options.visible_bounds_cm.max.x,
            PlanRulerOrientation::Vertical => options.visible_bounds_cm.max.y,
        };
        let source_min = visible_min - 1.0 / layout_scale;
        let screen = |value: f32| (value - visible_min) * layout_scale;
        let base = self.cross_size_px - 1.0;
        let minor_width = 0.5 * options.resolution_scale;
        let minor_tick = 5.0 * options.resolution_scale;
        match options.orientation {
            PlanRulerOrientation::Horizontal => {
                self.push_line(
                    Vec2::new(screen(source_min), base - minor_width / 2.0),
                    Vec2::new(screen(visible_max), base - minor_width / 2.0),
                    minor_width,
                );
                for_java_ticks(
                    source_min,
                    visible_max,
                    self.grid.minor_step_cm,
                    false,
                    |value| {
                        let x = screen(value);
                        self.push_line(
                            Vec2::new(x, self.cross_size_px - minor_tick),
                            Vec2::new(x, self.cross_size_px),
                            minor_width,
                        );
                    },
                );
            }
            PlanRulerOrientation::Vertical => {
                let x = if options.left_to_right {
                    base - minor_width / 2.0
                } else {
                    minor_width / 2.0
                };
                self.push_line(
                    Vec2::new(x, screen(source_min)),
                    Vec2::new(x, screen(visible_max)),
                    minor_width,
                );
                for_java_ticks(
                    source_min,
                    visible_max,
                    self.grid.minor_step_cm,
                    false,
                    |value| {
                        let y = screen(value);
                        let (from, to) = if options.left_to_right {
                            (
                                Vec2::new(self.cross_size_px - minor_tick, y),
                                Vec2::new(self.cross_size_px, y),
                            )
                        } else {
                            (Vec2::new(0.0, y), Vec2::new(minor_tick, y))
                        };
                        self.push_line(from, to, minor_width);
                    },
                );
            }
        }

        // This is the only source-defined label suppression rule. The Java
        // revision has no pairwise text-overlap pruning.
        if self.grid.major_step_cm == self.grid.minor_step_cm {
            return;
        }
        let major_width = 1.5 * options.resolution_scale;
        let baseline_cross = metrics_provider.line_metrics(font_request).ascent
            - 2.0 * options.resolution_scale
            + 1.0;
        for_java_ticks(
            source_min,
            visible_max,
            self.grid.major_step_cm,
            true,
            |value| {
                let along = screen(value);
                let text = format_ruler_value(value, options.length_unit);
                let layout = PlanTextLayout::java(
                    &text,
                    font_request,
                    TextAlign::Left,
                    false,
                    metrics_provider,
                );
                match options.orientation {
                    PlanRulerOrientation::Horizontal => {
                        self.push_line(
                            Vec2::new(along, 0.0),
                            Vec2::new(along, self.cross_size_px),
                            major_width,
                        );
                        self.primitives.push(PlanRulerPrimitive::Text {
                            baseline_px: Vec2::new(
                                along + 3.0 * options.resolution_scale,
                                baseline_cross,
                            ),
                            angle_radians: 0.0,
                            value: text,
                            layout_px: layout,
                        });
                    }
                    PlanRulerOrientation::Vertical if options.left_to_right => {
                        self.push_line(
                            Vec2::new(0.0, along),
                            Vec2::new(self.cross_size_px, along),
                            major_width,
                        );
                        let width = layout.lines.first().map_or(0.0, |line| line.width);
                        self.primitives.push(PlanRulerPrimitive::Text {
                            baseline_px: Vec2::new(
                                baseline_cross,
                                along + width + 3.0 * options.resolution_scale,
                            ),
                            angle_radians: -std::f32::consts::FRAC_PI_2,
                            value: text,
                            layout_px: layout,
                        });
                    }
                    PlanRulerOrientation::Vertical => {
                        self.push_line(
                            Vec2::new(0.0, along),
                            Vec2::new(self.cross_size_px, along),
                            major_width,
                        );
                        self.primitives.push(PlanRulerPrimitive::Text {
                            baseline_px: Vec2::new(
                                self.cross_size_px - baseline_cross,
                                along + 3.0 * options.resolution_scale,
                            ),
                            angle_radians: std::f32::consts::FRAC_PI_2,
                            value: text,
                            layout_px: layout,
                        });
                    }
                }
            },
        );
    }

    fn push_line(&mut self, from_px: Vec2, to_px: Vec2, width_px: f32) {
        self.primitives.push(PlanRulerPrimitive::Line {
            from_px,
            to_px,
            width_px,
        });
    }
}

fn for_java_ticks(
    min: f32,
    max: f32,
    step: f32,
    include_previous_main: bool,
    mut push: impl FnMut(f32),
) {
    let mut multiplier = (min / step).trunc() as i64;
    if include_previous_main {
        multiplier -= 1;
    }
    let mut value = multiplier as f64 * f64::from(step);
    let max = f64::from(max);
    let step = f64::from(step);
    while value < max {
        push(value as f32);
        value += step;
    }
}

pub fn format_ruler_value(value_cm: f32, unit: LengthUnitSystem) -> String {
    let value_cm = if value_cm.abs() < 1.0e-5 {
        0.0
    } else {
        value_cm
    };
    match unit {
        LengthUnitSystem::Metric => {
            let meters = f64::from(value_cm) / 100.0;
            let value = grouped_integer(round_ties_even_i64(meters));
            if value_cm == 0.0 {
                format!("{value}m")
            } else {
                value
            }
        }
        LengthUnitSystem::Imperial => {
            // Java narrows the double tick coordinate to float before calling
            // `centimeterToFoot`, then NumberFormat performs HALF_EVEN rounding.
            let feet = f64::from(value_cm / 30.48_f32);
            format!("{}'", grouped_integer(round_ties_even_i64(feet)))
        }
    }
}

fn round_ties_even_i64(value: f64) -> i64 {
    value.round_ties_even() as i64
}

fn push_f32(bytes: &mut Vec<u8>, value: f32) {
    bytes.extend_from_slice(&value.to_bits().to_le_bytes());
}

fn push_vec2(bytes: &mut Vec<u8>, value: Vec2) {
    push_f32(bytes, value.x);
    push_f32(bytes, value.y);
}

fn push_string(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend_from_slice(&(value.len() as u32).to_le_bytes());
    bytes.extend_from_slice(value.as_bytes());
}

fn push_layout(bytes: &mut Vec<u8>, layout: &PlanTextLayout) {
    push_f32(bytes, layout.metrics.ascent);
    push_f32(bytes, layout.metrics.descent);
    push_f32(bytes, layout.metrics.leading);
    for point in layout.bounds {
        push_vec2(bytes, point);
    }
    bytes.extend_from_slice(&(layout.lines.len() as u32).to_le_bytes());
    for line in &layout.lines {
        bytes.extend_from_slice(&(line.line_index as u32).to_le_bytes());
        push_string(bytes, &line.value);
        push_f32(bytes, line.width);
        push_vec2(bytes, line.baseline);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds() -> ModelRect {
        ModelRect::new(Vec2::new(-10.0, -10.0), Vec2::new(210.0, 110.0))
    }

    #[test]
    fn windows_profile_separates_grid_decision_and_layout_scale() {
        let list = PlanRulerDisplayList::from_options(PlanRulerOptions::windows_tahoma_11(
            bounds(),
            1.763,
            LengthUnitSystem::Imperial,
            PlanRulerOrientation::Horizontal,
        ));
        assert_eq!(list.grid.minor_step_cm, 7.62);
        assert_eq!(list.grid.major_step_cm, 30.48);
        assert_eq!(list.cross_size_px, 17.0);
        let labels = list
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                PlanRulerPrimitive::Text { value, .. } => Some(value.as_str()),
                PlanRulerPrimitive::Line { .. } => None,
            })
            .collect::<Vec<_>>();
        assert!(labels.contains(&"0'"));
    }

    #[test]
    fn negative_tick_origin_uses_java_truncation_not_floor() {
        let mut values = Vec::new();
        for_java_ticks(-9.0, 11.0, 10.0, false, |value| values.push(value));
        assert_eq!(values, [0.0, 10.0]);
        values.clear();
        for_java_ticks(-9.0, 11.0, 10.0, true, |value| values.push(value));
        assert_eq!(values, [-10.0, 0.0, 10.0]);
    }

    #[test]
    fn main_equal_to_minor_suppresses_source_labels_and_major_ticks() {
        let list = PlanRulerDisplayList::from_options(PlanRulerOptions::windows_tahoma_11(
            bounds(),
            0.001,
            LengthUnitSystem::Metric,
            PlanRulerOrientation::Horizontal,
        ));
        assert_eq!(list.grid.minor_step_cm, list.grid.major_step_cm);
        assert!(list
            .primitives()
            .iter()
            .all(|primitive| matches!(primitive, PlanRulerPrimitive::Line { width_px, .. } if *width_px == 0.5 * JAVA_WINDOWS_RESOLUTION_SCALE)));
    }

    #[test]
    fn ruler_format_is_locale_independent_and_avoids_negative_zero() {
        assert_eq!(
            format_ruler_value(-0.000001, LengthUnitSystem::Metric),
            "0m"
        );
        assert_eq!(
            format_ruler_value(123_400.0, LengthUnitSystem::Metric),
            "1,234"
        );
        assert_eq!(
            format_ruler_value(30_480.0, LengthUnitSystem::Imperial),
            "1,000'"
        );
    }

    #[test]
    fn repeat_projection_has_stable_hash() {
        let options = PlanRulerOptions::windows_tahoma_11(
            bounds(),
            1.763,
            LengthUnitSystem::Imperial,
            PlanRulerOrientation::Vertical,
        );
        assert_eq!(
            PlanRulerDisplayList::from_options(options).canonical_hash64(),
            PlanRulerDisplayList::from_options(options).canonical_hash64()
        );
    }
}
