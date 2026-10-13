use std::io::Cursor;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ColorType, ImageEncoder, codecs::png::PngEncoder};
use sh3d_render::{
    Color, DrawPrimitive, LineCap, LineJoin, ModelRect, PlanDisplayList, PrimitiveGeometry,
};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq)]
pub struct SvgOptions {
    pub title: String,
    pub creator: String,
    pub margin_cm: f32,
    pub include_background: bool,
}

impl Default for SvgOptions {
    fn default() -> Self {
        Self {
            title: String::new(),
            creator: String::new(),
            margin_cm: 1.0,
            include_background: true,
        }
    }
}

#[derive(Debug, Error)]
pub enum SvgError {
    #[error("SVG bounds and margin must be finite and non-empty")]
    InvalidBounds,
    #[error("couldn't encode embedded plan image: {0}")]
    Image(#[from] image::ImageError),
}

/// Serializes the backend-neutral plan list into deterministic SVG 1.1.
///
/// The view box stays in model centimeters, as Java does with `svgScale=1`.
/// Grid and selection primitives are included only when the caller supplied
/// them in the display list.
pub fn export_plan_svg(
    list: &PlanDisplayList,
    bounds_cm: ModelRect,
    options: &SvgOptions,
) -> Result<Vec<u8>, SvgError> {
    if !bounds_cm.min.is_finite()
        || !bounds_cm.max.is_finite()
        || !options.margin_cm.is_finite()
        || options.margin_cm < 0.0
    {
        return Err(SvgError::InvalidBounds);
    }
    let size = bounds_cm.max - bounds_cm.min;
    if size.x < 0.0 || size.y < 0.0 {
        return Err(SvgError::InvalidBounds);
    }
    let width = size.x + options.margin_cm * 2.0;
    let height = size.y + options.margin_cm * 2.0;
    let offset_x = -bounds_cm.min.x + options.margin_cm;
    let offset_y = -bounds_cm.min.y + options.margin_cm;

    let mut output = String::new();
    output.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    output.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" version=\"1.1\"");
    output.push_str(&format!(
        " width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n",
        number(width),
        number(height),
        number(width),
        number(height)
    ));
    output.push_str("  <title>");
    escape_text(&mut output, &options.title);
    output.push_str("</title>\n  <metadata>Created for ");
    escape_text(&mut output, &options.creator);
    output.push_str("</metadata>\n");
    output.push_str(&format!(
        "  <g transform=\"translate({} {})\">\n",
        number(offset_x),
        number(offset_y)
    ));

    if options.include_background
        && let Some(background) = list.background_image()
    {
        let image = &background.image;
        let mut png = Cursor::new(Vec::new());
        PngEncoder::new(&mut png).write_image(
            &image.rgba8,
            image.width_px,
            image.height_px,
            ColorType::Rgba8.into(),
        )?;
        let encoded = STANDARD.encode(png.into_inner());
        output.push_str(&format!(
            "    <image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" opacity=\"{}\" preserveAspectRatio=\"none\" xlink:href=\"data:image/png;base64,{}\"/>\n",
            number(image.top_left_cm.x),
            number(image.top_left_cm.y),
            number(image.width_px as f32 * image.pixel_scale_cm),
            number(image.height_px as f32 * image.pixel_scale_cm),
            number(image.opacity),
            encoded
        ));
    }
    for primitive in list.primitives() {
        write_primitive(&mut output, primitive);
    }
    output.push_str("  </g>\n</svg>\n");
    Ok(output.into_bytes())
}

pub(crate) fn write_primitive(output: &mut String, primitive: &DrawPrimitive) {
    let tag = match &primitive.geometry {
        PrimitiveGeometry::Line { from_cm, to_cm } => format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"",
            number(from_cm.x),
            number(from_cm.y),
            number(to_cm.x),
            number(to_cm.y)
        ),
        PrimitiveGeometry::Polyline { points_cm, closed } => format!(
            "<{} points=\"{}\"",
            if *closed { "polygon" } else { "polyline" },
            points(points_cm)
        ),
        PrimitiveGeometry::Polygon { points_cm } => {
            format!("<polygon points=\"{}\"", points(points_cm))
        }
        PrimitiveGeometry::Circle {
            center_cm,
            radius_cm,
        } => format!(
            "<circle cx=\"{}\" cy=\"{}\" r=\"{}\"",
            number(center_cm.x),
            number(center_cm.y),
            number(*radius_cm)
        ),
        PrimitiveGeometry::Text {
            position_cm,
            angle_radians,
            ..
        } => {
            let Some(text) = primitive.style.text.as_ref() else {
                return;
            };
            output.push_str("    <text xml:space=\"preserve\"");
            output.push_str(&format!(
                " transform=\"translate({} {})",
                number(position_cm.x),
                number(position_cm.y)
            ));
            if *angle_radians != 0.0 {
                output.push_str(&format!(" rotate({})", number(angle_radians.to_degrees())));
            }
            output.push('"');
            write_style(output, primitive);
            output.push_str(">\n");
            // PlanComponent paints from the last line upwards. Preserve that
            // overdraw order even though ordinary non-overlapping text looks
            // identical in logical order.
            for line in text.layout.lines.iter().rev() {
                output.push_str(&format!(
                    "      <tspan x=\"{}\" y=\"{}\">",
                    number(line.baseline.x),
                    number(line.baseline.y)
                ));
                escape_text(output, &line.value);
                output.push_str("</tspan>\n");
            }
            output.push_str("    </text>\n");
            return;
        }
    };
    output.push_str("    ");
    output.push_str(&tag);
    write_style(output, primitive);
    output.push_str("/>\n");
}

fn write_style(output: &mut String, primitive: &DrawPrimitive) {
    if let Some(text) = &primitive.style.text {
        write_color(output, "fill", text.color);
        if let Some(outline) = text.outline_color {
            write_color(output, "stroke", outline);
            output.push_str(&format!(
                " stroke-width=\"{}\" stroke-linecap=\"square\" stroke-linejoin=\"miter\" paint-order=\"stroke fill\"",
                number(text.layout.outline_stroke_width)
            ));
        } else {
            output.push_str(" stroke=\"none\"");
        }
        output.push_str(&format!(
            " font-size=\"{}\"",
            number(text.layout.outline_font_size.unwrap_or(text.size_cm))
        ));
        // Per-line Java alignment is already encoded in each baseline.x.
        output.push_str(" text-anchor=\"start\"");
        if text.bold {
            output.push_str(" font-weight=\"bold\"");
        }
        if text.italic {
            output.push_str(" font-style=\"italic\"");
        }
        if let Some(font) = &text.font_name {
            output.push_str(" font-family=\"");
            escape_attribute(output, font);
            output.push('"');
        }
        return;
    }
    if let Some(fill) = primitive.style.fill {
        write_color(output, "fill", fill);
    } else {
        output.push_str(" fill=\"none\"");
    }
    if let Some(stroke) = &primitive.style.stroke {
        write_color(output, "stroke", stroke.color);
        output.push_str(&format!(" stroke-width=\"{}\"", number(stroke.width_cm)));
        output.push_str(match stroke.cap {
            LineCap::Butt => " stroke-linecap=\"butt\"",
            LineCap::Round => " stroke-linecap=\"round\"",
            LineCap::Square => " stroke-linecap=\"square\"",
        });
        output.push_str(match stroke.join {
            LineJoin::Miter => " stroke-linejoin=\"miter\"",
            LineJoin::Round => " stroke-linejoin=\"round\"",
            LineJoin::Bevel => " stroke-linejoin=\"bevel\"",
        });
        if !stroke.dash_pattern_cm.is_empty() {
            output.push_str(" stroke-dasharray=\"");
            output.push_str(
                &stroke
                    .dash_pattern_cm
                    .iter()
                    .map(|value| number(*value))
                    .collect::<Vec<_>>()
                    .join(","),
            );
            output.push('"');
            if stroke.dash_offset_cm != 0.0 {
                output.push_str(&format!(
                    " stroke-dashoffset=\"{}\"",
                    number(stroke.dash_offset_cm)
                ));
            }
        }
    } else {
        output.push_str(" stroke=\"none\"");
    }
}

fn write_color(output: &mut String, property: &str, color: Color) {
    let alpha = (color.0 >> 24) as u8;
    output.push_str(&format!(" {property}=\"#{:06x}\"", color.0 & 0x00ff_ffff));
    if alpha != u8::MAX {
        output.push_str(&format!(
            " {property}-opacity=\"{}\"",
            number(f32::from(alpha) / 255.0)
        ));
    }
}

fn points(points: &[glam::Vec2]) -> String {
    points
        .iter()
        .map(|point| format!("{},{}", number(point.x), number(point.y)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn number(value: f32) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    let mut result = format!("{value:.6}");
    while result.ends_with('0') {
        result.pop();
    }
    if result.ends_with('.') {
        result.pop();
    }
    result
}

fn escape_text(output: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(character),
        }
    }
}

fn escape_attribute(output: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            _ => output.push(character),
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use sh3d_core::{
        Home, HomePieceOfFurniture, Label, TextAlignment, TextStyle as ModelTextStyle,
    };
    use sh3d_render::{CompassDisplay, PlanDisplayOptions, PlanViewport, StyleRole};
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn svg_is_deterministic_valid_shape_markup() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("piece", "A&B", 100.0, 50.0, 80.0);
        piece.x = 50.0;
        piece.y = 25.0;
        piece.name_visible = true;
        home.furniture.push(piece);
        let bounds = ModelRect::new(Vec2::ZERO, Vec2::new(100.0, 50.0));
        let list = PlanDisplayList::from_home(
            &home,
            PlanViewport::new(bounds, 1.0),
            &PlanDisplayOptions {
                grid_visible: false,
                ..PlanDisplayOptions::default()
            },
        );
        let options = SvgOptions {
            title: "Home <1>".into(),
            creator: "A&B".into(),
            ..SvgOptions::default()
        };
        let first = export_plan_svg(&list, bounds, &options).unwrap();
        let second = export_plan_svg(&list, bounds, &options).unwrap();
        assert_eq!(first, second);
        let text = String::from_utf8(first).unwrap();
        assert!(text.contains("<title>Home &lt;1&gt;</title>"));
        assert!(text.contains("<polygon"));
        assert!(text.contains(">A&amp;B</tspan>"));
        assert!(text.ends_with("</svg>\n"));
    }

    #[test]
    fn svg_export_keeps_explicit_bounds_and_excludes_the_live_viewport_grid() {
        let mut home = Home::default();
        home.compass.visible = false;
        let mut piece = HomePieceOfFurniture::new("piece", "Piece", 100.0, 50.0, 80.0);
        piece.x = 50.0;
        piece.y = 25.0;
        home.furniture.push(piece);
        let export_bounds = ModelRect::new(Vec2::ZERO, Vec2::new(100.0, 50.0));
        let far_live_viewport = ModelRect::new(
            Vec2::new(1_000_000.0, 2_000_000.0),
            Vec2::new(1_002_000.0, 2_001_000.0),
        );
        let list = PlanDisplayList::from_home(
            &home,
            PlanViewport::new(far_live_viewport, 0.5),
            &PlanDisplayOptions {
                grid_visible: false,
                compass: CompassDisplay::from(&home.compass),
                ..PlanDisplayOptions::default()
            },
        );
        assert!(
            list.primitives()
                .iter()
                .all(|primitive| primitive.style.role != StyleRole::GridMinor
                    && primitive.style.role != StyleRole::GridMajor)
        );
        let svg = String::from_utf8(
            export_plan_svg(
                &list,
                export_bounds,
                &SvgOptions {
                    margin_cm: 0.0,
                    ..SvgOptions::default()
                },
            )
            .unwrap(),
        )
        .unwrap();
        assert!(svg.contains("width=\"100\" height=\"50\" viewBox=\"0 0 100 50\""));
        assert!(!svg.contains("<line"));
    }

    #[test]
    fn svg_consumes_java_multiline_baselines_rotation_and_outline_profile() {
        let mut home = Home::default();
        home.compass.visible = false;
        home.labels.push(Label {
            id: "label".into(),
            properties: BTreeMap::new(),
            text: "Top\nBottom".to_owned(),
            x: 10.0,
            y: 20.0,
            style: Some(ModelTextStyle {
                font_name: Some("Tahoma".to_owned()),
                font_size: 20.0,
                bold: true,
                italic: true,
                alignment: TextAlignment::Right,
            }),
            color: Some(0x0012_3456),
            outline_color: Some(0x0065_4321),
            angle: std::f32::consts::FRAC_PI_2,
            pitch: None,
            elevation: 0.0,
            level_id: None,
        });
        let bounds = ModelRect::new(Vec2::ZERO, Vec2::splat(100.0));
        let list = PlanDisplayList::from_home(
            &home,
            PlanViewport::new(bounds, 1.0),
            &PlanDisplayOptions {
                grid_visible: false,
                compass: CompassDisplay::from(&home.compass),
                ..PlanDisplayOptions::default()
            },
        );
        let primitive = list
            .primitives()
            .iter()
            .find(|primitive| primitive.style.role == StyleRole::Label)
            .expect("label text");
        let layout = &primitive.style.text.as_ref().expect("text style").layout;
        let svg = String::from_utf8(
            export_plan_svg(&list, bounds, &SvgOptions::default()).expect("SVG export"),
        )
        .expect("UTF-8 SVG");
        assert!(
            svg.contains("<text xml:space=\"preserve\" transform=\"translate(10 20) rotate(90)\"")
        );
        assert!(svg.contains(
            "stroke-width=\"1\" stroke-linecap=\"square\" stroke-linejoin=\"miter\" paint-order=\"stroke fill\""
        ));
        assert!(svg.contains("font-size=\"19\" text-anchor=\"start\""));
        for line in &layout.lines {
            assert!(svg.contains(&format!(
                "<tspan x=\"{}\" y=\"{}\">{}",
                number(line.baseline.x),
                number(line.baseline.y),
                line.value
            )));
        }
        assert!(svg.find(">Bottom</tspan>").unwrap() < svg.find(">Top</tspan>").unwrap());
    }
}
