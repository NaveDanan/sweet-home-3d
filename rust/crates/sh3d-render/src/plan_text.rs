//! Deterministic Java `PlanComponent` text layout.
//!
//! `FontMetrics` is toolkit-owned in Swing, so the projection accepts a small
//! metrics abstraction. The default implementation pins the Windows Basic-LAF
//! profile used by the source oracle: Tahoma 11 and resolution scale 11 / 12.

use glam::Vec2;

use crate::TextAlign;

pub const JAVA_WINDOWS_RESOLUTION_SCALE: f32 = 11.0 / 12.0;
pub const JAVA_WINDOWS_UI_FONT_SIZE_PX: f32 = 11.0;

#[derive(Debug, Clone, PartialEq)]
pub struct PlanFontRequest {
    pub family: Option<String>,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanFontLineMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub leading: f32,
}

impl PlanFontLineMetrics {
    pub fn height(self) -> f32 {
        self.ascent + self.descent + self.leading
    }
}

/// Backend-independent boundary corresponding to the two `FontMetrics` calls
/// made by Java's `paintText` / `getTextBounds` paths.
pub trait PlanFontMetricsProvider {
    fn line_metrics(&self, request: &PlanFontRequest) -> PlanFontLineMetrics;
    fn string_width(&self, request: &PlanFontRequest, text: &str) -> f32;
}

/// Fixed metrics sampled from the bundled JDK 8 on Windows with Tahoma.
///
/// AWT snaps each glyph advance independently, which is why this uses the
/// font's 1000-unit advances and rounds per Unicode scalar instead of scaling
/// a whole string width. Italic Tahoma keeps the plain advances; bold-italic
/// keeps the bold advances, matching the source oracle.
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowsTahomaFontMetrics;

pub const WINDOWS_TAHOMA_FONT_METRICS: WindowsTahomaFontMetrics = WindowsTahomaFontMetrics;

impl PlanFontMetricsProvider for WindowsTahomaFontMetrics {
    fn line_metrics(&self, request: &PlanFontRequest) -> PlanFontLineMetrics {
        let size = request.size.max(0.0);
        PlanFontLineMetrics {
            // The JDK 8 Tahoma strike reports ascent equal to integral derived
            // sizes and a 20.7% descent rounded upward.
            ascent: size.ceil(),
            descent: (size * 0.207).ceil(),
            leading: 0.0,
        }
    }

    fn string_width(&self, request: &PlanFontRequest, text: &str) -> f32 {
        if request.size.to_bits() == 11.0_f32.to_bits() {
            return text
                .chars()
                .map(|character| f32::from(tahoma_11_advance(character, request.bold)))
                .sum();
        }
        let advances = if request.bold {
            &TAHOMA_BOLD_ADVANCES
        } else {
            &TAHOMA_PLAIN_ADVANCES
        };
        text.chars()
            .map(|character| {
                let units = tahoma_advance(advances, character, request.bold);
                (units * request.size.max(0.0) / 1000.0).round()
            })
            .sum()
    }
}

fn tahoma_11_advance(character: char, bold: bool) -> u8 {
    let index = if (' '..='~').contains(&character) {
        Some(character as usize - ' ' as usize)
    } else {
        match character {
            '\u{b2}' => Some(95),
            '\u{215b}' => Some(96),
            '\u{bc}' => Some(97),
            '\u{215c}' => Some(98),
            '\u{bd}' => Some(99),
            '\u{215d}' => Some(100),
            '\u{be}' => Some(101),
            '\u{215e}' => Some(102),
            _ => None,
        }
    };
    index.map_or(if bold { 12 } else { 11 }, |index| {
        if bold {
            TAHOMA_BOLD_11_ADVANCES[index]
        } else {
            TAHOMA_PLAIN_11_ADVANCES[index]
        }
    })
}

#[rustfmt::skip]
const TAHOMA_PLAIN_11_ADVANCES: [u8; 103] = [
    3,4,4,8,6,11,7,2,4,4,6,8,4,4,4,4,6,6,6,6,6,6,6,6,6,6,4,4,8,8,8,5,
    10,7,6,7,7,6,6,7,7,4,5,6,5,8,7,8,6,8,7,6,6,7,6,10,6,6,6,4,4,4,8,6,
    6,6,6,5,6,6,4,6,6,2,3,5,2,8,6,6,6,6,4,5,4,6,6,8,6,6,5,5,4,5,8,
    5,11,11,11,11,11,11,11,
];

#[rustfmt::skip]
const TAHOMA_BOLD_11_ADVANCES: [u8; 103] = [
    3,3,6,9,7,13,9,3,5,5,7,9,3,5,3,6,7,7,7,7,7,7,7,7,7,7,3,3,9,9,9,6,
    10,8,7,7,8,6,6,8,8,5,6,7,6,10,7,8,7,8,8,7,7,8,7,11,7,7,7,5,6,5,9,7,
    6,7,7,6,7,7,4,7,7,3,4,7,3,11,7,7,7,7,5,6,5,7,7,9,7,7,6,7,7,7,9,
    6,12,12,12,12,12,12,12,
];

fn tahoma_advance(advances: &[u16; 95], character: char, bold: bool) -> f32 {
    if (' '..='~').contains(&character) {
        return f32::from(advances[character as usize - ' ' as usize]);
    }
    match character {
        '\u{b2}' => {
            if bold {
                539.0
            } else {
                493.0
            }
        }
        '\u{215b}' | '\u{bc}' | '\u{215c}' | '\u{bd}' | '\u{215d}' | '\u{be}' | '\u{215e}' => {
            if bold {
                1128.0
            } else {
                1000.0
            }
        }
        // Tahoma's missing / broad-glyph fallback is deterministic at one em.
        _ => {
            if bold {
                1128.0
            } else {
                1000.0
            }
        }
    }
}

#[rustfmt::skip]
const TAHOMA_PLAIN_ADVANCES: [u16; 95] = [
    313,332,401,728,546,977,674,211,383,383,546,728,303,363,303,382,
    546,546,546,546,546,546,546,546,546,546,354,354,728,728,728,474,
    909,600,589,601,678,561,521,667,675,373,417,588,498,771,667,708,
    551,708,621,557,584,656,597,902,581,576,559,383,382,383,728,546,
    546,525,553,461,553,526,318,553,558,229,282,498,229,840,558,543,
    553,553,360,446,334,558,498,742,495,498,444,480,382,480,728,
];

#[rustfmt::skip]
const TAHOMA_BOLD_ADVANCES: [u16; 95] = [
    293,343,489,818,637,1199,781,275,454,454,637,818,313,431,313,577,
    637,637,637,637,637,637,637,637,637,637,363,363,818,818,818,566,
    920,685,686,667,757,615,581,745,764,483,500,696,572,893,771,770,
    657,770,726,633,612,739,675,1028,685,670,623,454,577,454,818,637,
    546,599,632,527,629,594,382,629,640,302,363,603,302,954,640,617,
    629,629,434,515,416,640,579,890,605,576,526,623,637,623,818,
];

#[derive(Debug, Clone, PartialEq)]
pub struct PlanTextLineLayout {
    /// Original line index. Java paints in reverse order, but the display list
    /// retains logical order and records each final baseline explicitly.
    pub line_index: usize,
    pub value: String,
    pub width: f32,
    pub baseline: Vec2,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanTextLayout {
    pub metrics: PlanFontLineMetrics,
    pub lines: Vec<PlanTextLineLayout>,
    /// Unrotated Java `getTextBounds` corners relative to the text anchor.
    pub bounds: [Vec2; 4],
    pub outline_stroke_width: f32,
    pub outline_font_size: Option<f32>,
}

impl PlanTextLayout {
    pub fn java(
        value: &str,
        request: &PlanFontRequest,
        align: TextAlign,
        outlined: bool,
        provider: &dyn PlanFontMetricsProvider,
    ) -> Self {
        let line_values = java_split_lines(value);
        let metrics = provider.line_metrics(request);
        let height = metrics.height();
        let widths = line_values
            .iter()
            .map(|line| provider.string_width(request, line))
            .collect::<Vec<_>>();
        let widest = widths.iter().copied().fold(0.0_f32, f32::max);
        if line_values.is_empty() {
            return Self {
                metrics,
                lines: Vec::new(),
                bounds: [Vec2::ZERO; 4],
                outline_stroke_width: 0.0,
                outline_font_size: None,
            };
        }
        let bounds_x = alignment_offset(align, widest);
        let bounds_top = -metrics.ascent - height * (line_values.len().saturating_sub(1) as f32);
        let bounds_bottom = -metrics.ascent + height;
        let bounds = [
            Vec2::new(bounds_x, bounds_top),
            Vec2::new(bounds_x + widest, bounds_top),
            Vec2::new(bounds_x + widest, bounds_bottom),
            Vec2::new(bounds_x, bounds_bottom),
        ];
        let outline_stroke_width = if outlined { request.size * 0.05 } else { 0.0 };
        let outline_font_size = outlined.then_some(request.size - outline_stroke_width);
        let line_count = line_values.len();
        let lines = line_values
            .into_iter()
            .zip(widths)
            .enumerate()
            .map(|(line_index, (value, width))| PlanTextLineLayout {
                line_index,
                value,
                width,
                baseline: Vec2::new(
                    alignment_offset(align, width) + outline_stroke_width / 2.0,
                    -height * (line_count - 1 - line_index) as f32,
                ),
            })
            .collect();
        Self {
            metrics,
            lines,
            bounds,
            outline_stroke_width,
            outline_font_size,
        }
    }

    pub fn transformed_bounds(&self, anchor: Vec2, angle_radians: f32) -> [Vec2; 4] {
        let (sin, cos) = angle_radians.sin_cos();
        self.bounds.map(|point| {
            anchor + Vec2::new(point.x * cos - point.y * sin, point.x * sin + point.y * cos)
        })
    }
}

fn alignment_offset(align: TextAlign, width: f32) -> f32 {
    match align {
        TextAlign::Left => 0.0,
        TextAlign::Center => -width / 2.0,
        TextAlign::Right => -width,
    }
}

fn java_split_lines(value: &str) -> Vec<String> {
    if value.is_empty() {
        return vec![String::new()];
    }
    let mut lines = value.split('\n').map(str::to_owned).collect::<Vec<_>>();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tahoma_oracle_metrics_match_bundled_jdk8_windows_goldens() {
        let provider = WINDOWS_TAHOMA_FONT_METRICS;
        for (size, ascent, descent, room_width, imperial_width) in [
            (11.0, 11.0, 3.0, 74.0, 29.0),
            (18.0, 18.0, 4.0, 127.0, 49.0),
            (24.0, 24.0, 5.0, 168.0, 65.0),
        ] {
            let request = PlanFontRequest {
                family: Some("Tahoma".to_owned()),
                size,
                bold: false,
                italic: false,
            };
            assert_eq!(
                provider.line_metrics(&request),
                PlanFontLineMetrics {
                    ascent,
                    descent,
                    leading: 0.0
                }
            );
            assert_eq!(provider.string_width(&request, "Room 12.34 m²"), room_width);
            assert_eq!(provider.string_width(&request, "3'8⅜\""), imperial_width);
        }
    }

    #[test]
    fn java_multiline_layout_uses_last_line_baseline_and_per_line_alignment() {
        let request = PlanFontRequest {
            family: None,
            size: 18.0,
            bold: false,
            italic: false,
        };
        let layout = PlanTextLayout::java(
            "North\nN",
            &request,
            TextAlign::Center,
            false,
            &WINDOWS_TAHOMA_FONT_METRICS,
        );
        assert_eq!(layout.metrics.height(), 22.0);
        assert_eq!(layout.lines[0].baseline, Vec2::new(-22.0, -22.0));
        assert_eq!(layout.lines[1].baseline, Vec2::new(-6.0, 0.0));
        assert_eq!(layout.bounds[0], Vec2::new(-22.0, -40.0));
        assert_eq!(layout.bounds[2], Vec2::new(22.0, 4.0));
    }

    #[test]
    fn outlined_text_matches_java_five_percent_profile() {
        let request = PlanFontRequest {
            family: None,
            size: 20.0,
            bold: true,
            italic: false,
        };
        let layout = PlanTextLayout::java(
            "Label",
            &request,
            TextAlign::Left,
            true,
            &WINDOWS_TAHOMA_FONT_METRICS,
        );
        assert_eq!(layout.outline_stroke_width, 1.0);
        assert_eq!(layout.outline_font_size, Some(19.0));
        assert_eq!(layout.lines[0].baseline.x, 0.5);
    }

    #[test]
    fn java_split_discards_trailing_and_all_delimiter_lines() {
        let request = PlanFontRequest {
            family: None,
            size: 18.0,
            bold: false,
            italic: false,
        };
        let trailing = PlanTextLayout::java(
            "A\n",
            &request,
            TextAlign::Left,
            false,
            &WINDOWS_TAHOMA_FONT_METRICS,
        );
        assert_eq!(trailing.lines.len(), 1);
        let delimiters = PlanTextLayout::java(
            "\n",
            &request,
            TextAlign::Left,
            false,
            &WINDOWS_TAHOMA_FONT_METRICS,
        );
        assert!(delimiters.lines.is_empty());
        assert_eq!(delimiters.bounds, [Vec2::ZERO; 4]);
    }
}
