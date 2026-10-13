//! Deterministic drawing primitives for a Sweet Home 3D plan.
//!
//! The layer order follows `PlanComponent.paintHomeItems` in the Java source.
//! All geometry and stroke widths are expressed in model-space centimeters.

use glam::Vec2;
use sh3d_core::{
    Compass, DimensionLine, Home, HomePieceOfFurniture, Label, Level, ObjectId, Polyline,
    PolylineArrowStyle, PolylineCapStyle, PolylineDashStyle, PolylineJoinStyle, Room,
    TextAlignment, TextStyle as ModelTextStyle, Wall,
};

use crate::{
    BackgroundImageError, BackgroundImageOwner, DEFAULT_WALL_PATTERN, FurniturePlanImageKind,
    ImageInterpolation, PlanBackgroundImageResolver, PlanFontMetricsProvider, PlanFontRequest,
    PlanRasterImage, PlanTextLayout, ResolvedFurniturePlanImage, ResolvedPlanAssets,
    ResolvedPlanBackgroundImage, WALL_PATTERN_TILE_PX, WINDOWS_TAHOMA_FONT_METRICS,
    effective_wall_pattern, wall_pattern_image,
};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelRect {
    pub min: Vec2,
    pub max: Vec2,
}

impl ModelRect {
    pub fn new(min: Vec2, max: Vec2) -> Self {
        assert!(min.is_finite() && max.is_finite());
        assert!(min.x <= max.x && min.y <= max.y);
        Self { min, max }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanViewport {
    pub bounds_cm: ModelRect,
    pub pixels_per_centimeter: f32,
}

impl PlanViewport {
    pub fn new(bounds_cm: ModelRect, pixels_per_centimeter: f32) -> Self {
        assert!(pixels_per_centimeter.is_finite() && pixels_per_centimeter > 0.0);
        Self {
            bounds_cm,
            pixels_per_centimeter,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthUnitSystem {
    Metric,
    Imperial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanMeasurementFormat {
    Millimeters,
    /// Java `LengthUnit.CENTIMETER` and its square-meter area formatter.
    Centimeters,
    Meters,
    /// Java `LengthUnit.INCH`: feet/inches rounded to eighths and integer sq ft.
    FeetAndInches,
    InchFractions,
    DecimalInches,
    DecimalFeet,
}

impl PlanMeasurementFormat {
    pub fn for_unit_system(unit: LengthUnitSystem) -> Self {
        match unit {
            LengthUnitSystem::Metric => Self::Centimeters,
            LengthUnitSystem::Imperial => Self::FeetAndInches,
        }
    }

    pub fn format_length_cm(self, length_cm: f32) -> String {
        match self {
            Self::Millimeters => format_decimal(f64::from(length_cm) * 10.0, 0),
            Self::Centimeters => format_decimal(f64::from(length_cm), 1),
            Self::Meters => {
                let value = format_decimal(f64::from(length_cm) / 100.0, 3);
                match value.split_once('.') {
                    None => format!("{value}.00"),
                    Some((_, decimals)) if decimals.len() == 1 => format!("{value}0"),
                    _ => value,
                }
            }
            Self::FeetAndInches => format_feet_inches(length_cm),
            Self::InchFractions => format_inches(length_cm),
            Self::DecimalInches => format_decimal(f64::from(length_cm / 2.54), 3),
            Self::DecimalFeet => format_decimal(f64::from(length_cm / 30.48), 3),
        }
    }

    pub fn format_area_cm2(self, area_cm2: f32) -> String {
        match self {
            Self::Millimeters | Self::Centimeters | Self::Meters => {
                format!("{} m²", format_decimal(f64::from(area_cm2) / 10_000.0, 2))
            }
            Self::FeetAndInches | Self::InchFractions | Self::DecimalInches | Self::DecimalFeet => {
                let square_feet = f64::from(area_cm2) / (30.48_f64 * 30.48);
                if matches!(self, Self::DecimalInches | Self::DecimalFeet) {
                    format!("{} sq ft", format_decimal(square_feet, 2))
                } else {
                    format!(
                        "{} sq ft",
                        grouped_integer(square_feet.round_ties_even() as i64)
                    )
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompassDisplay {
    pub visible: bool,
    pub center_cm: Vec2,
    pub diameter_cm: f32,
    pub north_direction_radians: f32,
}

impl Default for CompassDisplay {
    fn default() -> Self {
        // Home.java constructs its compass with these values.
        Self {
            visible: true,
            center_cm: Vec2::new(-100.0, 50.0),
            diameter_cm: 100.0,
            north_direction_radians: 0.0,
        }
    }
}

impl From<&Compass> for CompassDisplay {
    fn from(compass: &Compass) -> Self {
        Self {
            visible: compass.visible,
            center_cm: Vec2::new(compass.x, compass.y),
            diameter_cm: compass.diameter,
            north_direction_radians: compass.north_direction,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanDisplayOptions {
    pub grid_visible: bool,
    /// Java paints adjacent-level references only in the interactive plan.
    pub other_levels_opacity: Option<f32>,
    pub length_unit: LengthUnitSystem,
    /// Stored Java plan scale used only by `getGridSize` / `getMainGridSize`.
    /// `None` preserves the previous behavior and uses the viewport's actual
    /// layout pixel scale. On HiDPI Java this is `layout_scale / resolutionScale`.
    pub grid_decision_pixels_per_centimeter: Option<f32>,
    /// Overrides measurement text independently of grid choice. `None`
    /// derives Java's common centimeter / foot-inch formatter from
    /// `length_unit`.
    pub measurement_format: Option<PlanMeasurementFormat>,
    /// Compass values supplied by the application. Use
    /// `CompassDisplay::from(&home.compass)` for model-exact values.
    pub compass: CompassDisplay,
    /// Compatibility override; model-exact callers rely on each piece's
    /// `name_visible` flag and leave this false.
    pub show_furniture_names: bool,
    /// Java `UserPreferences.isRoomFloorColoredOrTextured()`.
    pub room_floor_colored_or_textured: bool,
    /// Java `UserPreferences.getWallPattern()`: the pattern painted in walls
    /// whose own `pattern` is unset. Built-in pattern names only.
    pub wall_pattern: String,
    /// Font for text whose model style doesn't choose its own family.
    pub default_font_name: Option<String>,
}

impl Default for PlanDisplayOptions {
    fn default() -> Self {
        Self {
            grid_visible: true,
            other_levels_opacity: None,
            length_unit: LengthUnitSystem::Metric,
            grid_decision_pixels_per_centimeter: None,
            measurement_format: None,
            compass: CompassDisplay::default(),
            show_furniture_names: false,
            room_floor_colored_or_textured: true,
            wall_pattern: DEFAULT_WALL_PATTERN.to_owned(),
            default_font_name: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridSpec {
    pub minor_step_cm: f32,
    pub major_step_cm: f32,
}

impl GridSpec {
    /// Matches `PlanComponent.getGridSize` and `getMainGridSize`.
    pub fn for_scale(scale: f32, unit: LengthUnitSystem) -> Self {
        assert!(scale.is_finite() && scale > 0.0);
        const METRIC_MINOR: &[f32] = &[
            1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0,
            10_000.0,
        ];
        const METRIC_MAJOR: &[f32] = &[100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0];
        const IMPERIAL_MINOR: &[f32] = &[
            2.54, 5.08, 7.62, 15.24, 30.48, 91.44, 182.88, 365.76, 731.52, 1_463.04, 2_926.08,
            5_852.16, 11_704.32,
        ];
        const IMPERIAL_MAJOR: &[f32] = &[
            30.48, 91.44, 182.88, 365.76, 731.52, 1_463.04, 2_926.08, 5_852.16, 11_704.32,
        ];
        let (minor, major) = match unit {
            LengthUnitSystem::Metric => (METRIC_MINOR, METRIC_MAJOR),
            LengthUnitSystem::Imperial => (IMPERIAL_MINOR, IMPERIAL_MAJOR),
        };
        Self {
            minor_step_cm: choose_step(minor, scale, 10.0),
            major_step_cm: choose_step(major, scale, 50.0),
        }
    }
}

impl Default for GridSpec {
    fn default() -> Self {
        Self::for_scale(0.5, LengthUnitSystem::Metric)
    }
}

fn choose_step(steps: &[f32], scale: f32, threshold_px: f32) -> f32 {
    let mut index = 0;
    while index + 1 < steps.len() && steps[index] * scale < threshold_px {
        index += 1;
    }
    steps[index]
}

fn format_decimal(value: f64, max_decimals: usize) -> String {
    let mut formatted = format!("{value:.max_decimals$}");
    if formatted.contains('.') {
        while formatted.ends_with('0') {
            formatted.pop();
        }
        if formatted.ends_with('.') {
            formatted.pop();
        }
    }
    let (integer, fraction) = formatted
        .split_once('.')
        .map_or((formatted.as_str(), None), |(integer, fraction)| {
            (integer, Some(fraction))
        });
    let grouped = integer
        .parse::<i64>()
        .map_or_else(|_| integer.to_owned(), grouped_integer);
    fraction.map_or(grouped.clone(), |fraction| format!("{grouped}.{fraction}"))
}

fn format_feet_inches(length_cm: f32) -> String {
    const FRACTIONS: [char; 7] = ['⅛', '¼', '⅜', '½', '⅝', '¾', '⅞'];
    let negative = length_cm.is_sign_negative();
    // `InchFractionFormat` deliberately performs its conversions in float,
    // even though Format receives a double. Preserve those boundary bits.
    let absolute = length_cm.abs();
    let mut feet = (absolute / 30.48_f32).floor() as i64;
    let mut remaining_inches = (absolute - feet as f32 * 30.48_f32) / 2.54_f32;
    // Mirrors InchFractionFormat's rollover threshold before eighth rounding.
    if remaining_inches >= 11.9375 {
        feet += 1;
        remaining_inches -= 12.0;
    }
    let integer_inches = remaining_inches.floor() as i64;
    let eighth = ((remaining_inches - integer_inches as f32) * 8.0).round() as usize;
    let sign = if negative { "-" } else { "" };
    if remaining_inches < 0.0005 {
        format!("{sign}{}'", grouped_integer(feet))
    } else if eighth == 0 || eighth == 8 {
        let rounded_inches = (remaining_inches * 8.0).round() as i64 / 8;
        format!("{sign}{}'{rounded_inches}\"", grouped_integer(feet))
    } else {
        format!(
            "{sign}{}'{integer_inches}{}\"",
            grouped_integer(feet),
            FRACTIONS[eighth - 1]
        )
    }
}

fn format_inches(length_cm: f32) -> String {
    const FRACTIONS: [char; 7] = ['⅛', '¼', '⅜', '½', '⅝', '¾', '⅞'];
    let eighths = (length_cm.abs() / 2.54 * 8.0).round() as u64;
    let whole = eighths / 8;
    let fraction = (eighths % 8) as usize;
    let sign = if length_cm.is_sign_negative() {
        "-"
    } else {
        ""
    };
    if fraction == 0 {
        format!("{sign}{whole}\"")
    } else {
        format!("{sign}{whole}{}\"", FRACTIONS[fraction - 1])
    }
}

pub(crate) fn grouped_integer(value: i64) -> String {
    let negative = value.is_negative();
    let digits = value.unsigned_abs().to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(character);
    }
    if negative {
        format!("-{grouped}")
    } else {
        grouped
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum PlanLayer {
    BackgroundImage = 0,
    Grid = 1,
    OtherLevels = 5,
    Compass = 10,
    TerrainAnalysis = 11,
    TerrainContours = 12,
    TerrainObjects = 13,
    TerrainMarkers = 15,
    Rooms = 20,
    Walls = 30,
    Furniture = 40,
    Polylines = 50,
    PolylineSelection = 51,
    DimensionLines = 60,
    DimensionSelection = 61,
    RoomText = 70,
    FurnitureText = 80,
    Labels = 90,
    LabelSelection = 91,
    SectionMarkers = 92,
    TerrainSelection = 99,
    CompassSelection = 100,
    RoomSelection = 101,
    WallSelection = 102,
    FurnitureSelection = 103,
    AlignmentFeedback = 110,
    AngleFeedback = 111,
    DragFeedback = 112,
    SelectionRectangle = 113,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PlanItemKind {
    Compass,
    Room,
    Wall,
    Furniture,
    Polyline,
    DimensionLine,
    Label,
    TerrainControl,
    TerrainSurveyPoint,
    TerrainSurveyContour,
    TerrainSurveyBreakline,
    TerrainSurveyRegion,
    TerrainSurveyStep,
    TerrainReferenceLine,
    TerrainSketchPoint,
    TerrainSketchLink,
    SectionMarker,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimitiveSource {
    pub kind: PlanItemKind,
    pub id: ObjectId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color(pub u32);

impl Color {
    pub const BLACK: Self = Self(0xFF00_0000);
    pub const GRID: Self = Self(0xFFB8_B8B8);
    pub const ROOM: Self = Self(0xFF80_8080);
    pub const FURNITURE: Self = Self(0xFFF5_F5F5);
    pub const WALL: Self = Self(0xFFF0_F0F0);

    pub const fn from_rgb(rgb: u32) -> Self {
        Self(0xFF00_0000 | (rgb & 0x00FF_FFFF))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum LineCap {
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum LineJoin {
    Miter,
    Round,
    Bevel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StrokeStyle {
    pub color: Color,
    pub width_cm: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub dash_pattern_cm: Vec<f32>,
    pub dash_offset_cm: f32,
}

impl StrokeStyle {
    fn solid(color: Color, width_cm: f32) -> Self {
        Self {
            color,
            width_cm,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            dash_pattern_cm: Vec::new(),
            dash_offset_cm: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    pub color: Color,
    pub size_cm: f32,
    pub align: TextAlign,
    pub bold: bool,
    pub italic: bool,
    pub font_name: Option<String>,
    pub outline_color: Option<Color>,
    /// Retained for label/elevation-dimension aware backends. It doesn't alter
    /// Java's 2D glyph shape.
    pub pitch_radians: Option<f32>,
    /// Exact fixed-profile `PlanComponent.paintText` line baselines and bounds
    /// relative to `PrimitiveGeometry::Text.position_cm`.
    pub layout: PlanTextLayout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StyleRole {
    GridMinor,
    GridMajor,
    Compass,
    Room,
    Wall,
    Furniture,
    Polyline,
    PolylineArrow,
    Dimension,
    DimensionText,
    RoomName,
    RoomArea,
    FurnitureName,
    Label,
    SelectionOutline,
    SelectionPoint,
    HandleRotation,
    HandleElevation,
    HandleResize,
    HandleHeight,
    HandleArcExtent,
    HandleMoveText,
    HandleRotateText,
    AlignmentFeedback,
    SnapPointFeedback,
    AngleFeedback,
    SelectionRectangle,
    RoomFloorTexture,
    FurniturePlanImage,
    FurnitureOutline,
    DoorWindowCutout,
    DoorWindowSash,
    TerrainExistingContour,
    TerrainProposedContour,
    TerrainSurvey,
    TerrainSpotElevation,
    TerrainGradeLimit,
    TerrainPad,
    TerrainRetainingWall,
    TerrainPath,
    TerrainGradeArrow,
    TerrainNoData,
    TerrainAnalysis,
    TerrainIssue,
    SectionMarker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RasterRepeat {
    Clamp,
    Repeat,
}

/// Affine raster fill clipped by the primitive geometry. The two axes map the
/// full source image dimensions into model space.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanRasterFill {
    pub image: Arc<PlanRasterImage>,
    pub origin_cm: Vec2,
    pub x_axis_cm: Vec2,
    pub y_axis_cm: Vec2,
    pub repeat: RasterRepeat,
    pub opacity: f32,
    pub interpolation: ImageInterpolation,
    /// Multiplies every sampled pixel. Wall pattern tiles are white alpha
    /// masks tinted with the plan ink, like `SwingTools.getPatternImage`.
    pub tint: Option<Color>,
}

impl PlanRasterFill {
    /// Tinted, non-premultiplied RGBA8 pixels, for backends without a
    /// per-primitive colour multiplier.
    #[must_use]
    pub fn tinted_rgba8(&self) -> std::borrow::Cow<'_, [u8]> {
        let Some(tint) = self.tint else {
            return std::borrow::Cow::Borrowed(&self.image.rgba8);
        };
        let channels = [
            (tint.0 >> 16) & 0xFF,
            (tint.0 >> 8) & 0xFF,
            tint.0 & 0xFF,
            (tint.0 >> 24) & 0xFF,
        ];
        std::borrow::Cow::Owned(
            self.image
                .rgba8
                .chunks_exact(4)
                .flat_map(|pixel| {
                    let mut out = [0u8; 4];
                    for (index, value) in pixel.iter().enumerate() {
                        out[index] = ((u32::from(*value) * channels[index] + 127) / 255) as u8;
                    }
                    out
                })
                .collect(),
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawStyle {
    pub role: StyleRole,
    pub fill: Option<Color>,
    pub raster_fill: Option<PlanRasterFill>,
    pub stroke: Option<StrokeStyle>,
    pub text: Option<TextStyle>,
}

impl DrawStyle {
    fn shape(role: StyleRole, fill: Option<Color>, stroke: Option<StrokeStyle>) -> Self {
        Self {
            role,
            fill,
            raster_fill: None,
            stroke,
            text: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        role: StyleRole,
        model_style: Option<&ModelTextStyle>,
        default_font_name: Option<&str>,
        default_size_cm: f32,
        color: Color,
        outline_color: Option<Color>,
        pitch_radians: Option<f32>,
        value: &str,
        metrics_provider: &dyn PlanFontMetricsProvider,
    ) -> Self {
        let (size_cm, align, bold, italic, font_name) = model_style.map_or(
            (default_size_cm, TextAlign::Center, false, false, None),
            |style| {
                (
                    style.font_size,
                    text_alignment(style.alignment),
                    style.bold,
                    style.italic,
                    style.font_name.clone(),
                )
            },
        );
        let font_name = font_name.or_else(|| default_font_name.map(str::to_owned));
        let request = PlanFontRequest {
            family: font_name.clone(),
            size: size_cm,
            bold,
            italic,
        };
        let layout = PlanTextLayout::java(
            value,
            &request,
            align,
            outline_color.is_some(),
            metrics_provider,
        );
        Self {
            role,
            fill: None,
            raster_fill: None,
            stroke: None,
            text: Some(TextStyle {
                color,
                size_cm,
                align,
                bold,
                italic,
                font_name,
                outline_color,
                pitch_radians,
                layout,
            }),
        }
    }
}

fn text_alignment(alignment: TextAlignment) -> TextAlign {
    match alignment {
        TextAlignment::Left => TextAlign::Left,
        TextAlignment::Center => TextAlign::Center,
        TextAlignment::Right => TextAlign::Right,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PrimitiveGeometry {
    Line {
        from_cm: Vec2,
        to_cm: Vec2,
    },
    Polyline {
        points_cm: Vec<Vec2>,
        closed: bool,
    },
    Polygon {
        points_cm: Vec<Vec2>,
    },
    Circle {
        center_cm: Vec2,
        radius_cm: f32,
    },
    Text {
        position_cm: Vec2,
        angle_radians: f32,
        value: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawPrimitive {
    pub layer: PlanLayer,
    pub source: Option<PrimitiveSource>,
    pub style: DrawStyle,
    pub geometry: PrimitiveGeometry,
}

/// The raster pass that precedes Java's vector plan painting.
#[derive(Debug, Clone, PartialEq)]
pub struct BackgroundImageDraw {
    pub layer: PlanLayer,
    pub image: ResolvedPlanBackgroundImage,
}

/// A backend-neutral view of the complete plan paint order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlanDisplayEntry<'a> {
    BackgroundImage(&'a BackgroundImageDraw),
    Primitive(&'a DrawPrimitive),
}

impl PlanDisplayEntry<'_> {
    pub fn layer(self) -> PlanLayer {
        match self {
            Self::BackgroundImage(draw) => draw.layer,
            Self::Primitive(primitive) => primitive.layer,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlanDisplayList {
    background_image: Option<BackgroundImageDraw>,
    primitives: Vec<DrawPrimitive>,
    default_font_name: Option<String>,
}

impl PlanDisplayList {
    pub fn from_home(home: &Home, viewport: PlanViewport, options: &PlanDisplayOptions) -> Self {
        Self::from_home_with_background_assets_and_text_metrics(
            home,
            viewport,
            options,
            None,
            None,
            &WINDOWS_TAHOMA_FONT_METRICS,
        )
    }

    /// Additive entry point for a renderer / toolkit that can supply its own
    /// Java-compatible metrics while retaining deterministic plan geometry.
    pub fn from_home_with_text_metrics(
        home: &Home,
        viewport: PlanViewport,
        options: &PlanDisplayOptions,
        metrics_provider: &dyn PlanFontMetricsProvider,
    ) -> Self {
        Self::from_home_with_background_assets_and_text_metrics(
            home,
            viewport,
            options,
            None,
            None,
            metrics_provider,
        )
    }

    /// Projects a home and an already decoded background into deterministic
    /// paint order. Supplying the image separately lets applications cache
    /// archive I/O and decoding independently of cheap vector-list rebuilds.
    pub fn from_home_with_background(
        home: &Home,
        viewport: PlanViewport,
        options: &PlanDisplayOptions,
        background_image: Option<ResolvedPlanBackgroundImage>,
    ) -> Self {
        Self::from_home_with_background_and_assets(home, viewport, options, background_image, None)
    }

    /// Projects already cached plan imagery without coupling display-list
    /// rebuilding to archive I/O or image/model decoding.
    pub fn from_home_with_assets(
        home: &Home,
        viewport: PlanViewport,
        options: &PlanDisplayOptions,
        assets: &ResolvedPlanAssets,
    ) -> Self {
        Self::from_home_with_background_assets_and_text_metrics(
            home,
            viewport,
            options,
            None,
            Some(assets),
            &WINDOWS_TAHOMA_FONT_METRICS,
        )
    }

    pub fn from_home_with_background_and_assets(
        home: &Home,
        viewport: PlanViewport,
        options: &PlanDisplayOptions,
        background_image: Option<ResolvedPlanBackgroundImage>,
        assets: Option<&ResolvedPlanAssets>,
    ) -> Self {
        Self::from_home_with_background_assets_and_text_metrics(
            home,
            viewport,
            options,
            background_image,
            assets,
            &WINDOWS_TAHOMA_FONT_METRICS,
        )
    }

    pub fn from_home_with_background_assets_and_text_metrics(
        home: &Home,
        viewport: PlanViewport,
        options: &PlanDisplayOptions,
        background_image: Option<ResolvedPlanBackgroundImage>,
        assets: Option<&ResolvedPlanAssets>,
        metrics_provider: &dyn PlanFontMetricsProvider,
    ) -> Self {
        let mut list = Self {
            default_font_name: options.default_font_name.clone(),
            background_image: background_image.map(|image| BackgroundImageDraw {
                layer: PlanLayer::BackgroundImage,
                image,
            }),
            ..Self::default()
        };
        let pixel_cm = 1.0 / viewport.pixels_per_centimeter;
        list.push_grid_from_options(viewport, options);
        let selected_level = home
            .selected_level_id
            .as_ref()
            .and_then(|id| find_level(home, id));
        if let Some(opacity) = options.other_levels_opacity {
            list.push_other_levels(home, selected_level, opacity, pixel_cm);
        }
        if options.compass.visible && options.compass.diameter_cm > 0.0 {
            list.push_compass(&home.compass.id, options.compass);
        }
        list.push_terrain_plan(home, options.length_unit, pixel_cm, metrics_provider);

        let mut rooms = home
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, room)| {
                simple_item_is_viewable(home, room.level_id.as_ref(), selected_level)
            })
            .map(|(index, room)| (room_paint_rank(room), index, room))
            .collect::<Vec<_>>();
        rooms.sort_by_key(|(rank, index, _)| (*rank, *index));
        for (_, _, room) in &rooms {
            list.push_room(
                room,
                pixel_cm,
                options.room_floor_colored_or_textured,
                assets.and_then(|assets| assets.room_floor_texture(&room.id)),
            );
        }
        list.push_walls(
            home,
            home.walls
                .iter()
                .filter(|wall| wall_is_viewable(home, wall, selected_level)),
            pixel_cm,
            &options.wall_pattern,
        );

        let mut furniture = home
            .furniture
            .iter()
            .enumerate()
            .filter(|(_, piece)| {
                piece.visible && furniture_is_viewable(home, piece, selected_level)
            })
            .map(|(index, piece)| (ground_elevation(home, piece), index, piece))
            .collect::<Vec<_>>();
        furniture.sort_by(|(elevation_a, index_a, _), (elevation_b, index_b, _)| {
            elevation_a
                .total_cmp(elevation_b)
                .then(index_a.cmp(index_b))
        });
        for (_, _, piece) in &furniture {
            list.push_furniture_tree(home, piece, pixel_cm, assets);
        }
        for polyline in home
            .polylines
            .iter()
            .filter(|line| simple_item_is_viewable(home, line.level_id.as_ref(), selected_level))
        {
            list.push_polyline(polyline);
        }
        for line in home
            .dimension_lines
            .iter()
            .filter(|line| dimension_line_is_viewable(home, line, selected_level))
        {
            list.push_dimension_line(
                line,
                pixel_cm,
                options
                    .measurement_format
                    .unwrap_or_else(|| PlanMeasurementFormat::for_unit_system(options.length_unit)),
                metrics_provider,
            );
        }
        // Java paints these text passes after every base-plan shape.
        for (_, _, room) in &rooms {
            list.push_room_text(
                room,
                pixel_cm,
                options
                    .measurement_format
                    .unwrap_or_else(|| PlanMeasurementFormat::for_unit_system(options.length_unit)),
                metrics_provider,
            );
        }
        for (_, _, piece) in &furniture {
            list.push_furniture_names(piece, options.show_furniture_names, metrics_provider);
        }
        for label in home
            .labels
            .iter()
            .filter(|label| label_is_viewable(home, label, selected_level))
        {
            list.push_label(label, pixel_cm, metrics_provider);
        }
        list.apply_site(home, viewport, options, metrics_provider);
        if let Some(drawings) = &home.drawing_set {
            list.push_section_markers(drawings, viewport.bounds_cm, pixel_cm, metrics_provider);
        }
        debug_assert!(list.is_layer_ordered());
        list
    }

    fn apply_site(
        &mut self,
        home: &Home,
        viewport: PlanViewport,
        options: &PlanDisplayOptions,
        metrics: &dyn PlanFontMetricsProvider,
    ) {
        let Some(site) = home.site.as_ref() else {
            return;
        };
        self.dim_site_grid(site);
        let off = home.off_site_ids();
        for p in &mut self.primitives {
            if p.source
                .as_ref()
                .is_some_and(|source| off.contains(&source.id))
            {
                if let Some(stroke) = &mut p.style.stroke {
                    stroke.color.0 = (stroke.color.0 & 0x00ff_ffff) | 0x6000_0000;
                }
                if let Some(fill) = &mut p.style.fill {
                    fill.0 = (fill.0 & 0x00ff_ffff) | 0x6000_0000;
                }
                if let Some(text) = &mut p.style.text {
                    text.color.0 = (text.color.0 & 0x00ff_ffff) | 0x6000_0000;
                }
            }
        }
        if !site.visible {
            return;
        }
        let pixel = 1.0 / viewport.pixels_per_centimeter;
        let points = site.corners();
        let mut stroke = StrokeStyle::solid(Color::from_rgb(0x368776), pixel * 1.5);
        stroke.dash_pattern_cm = vec![pixel * 8.0, pixel * 5.0];
        self.push(DrawPrimitive {
            layer: PlanLayer::Labels,
            source: None,
            style: DrawStyle::shape(StyleRole::Dimension, None, Some(stroke)),
            geometry: PrimitiveGeometry::Polyline {
                points_cm: points.to_vec(),
                closed: true,
            },
        });
        let format = options
            .measurement_format
            .unwrap_or_else(|| PlanMeasurementFormat::for_unit_system(options.length_unit));
        for (a, b, length) in [(0, 1, site.width), (1, 2, site.depth)] {
            self.push_text(
                PlanLayer::Labels,
                PrimitiveSource {
                    kind: PlanItemKind::Compass,
                    id: site.id.clone(),
                },
                StyleRole::DimensionText,
                (points[a] + points[b]) * 0.5
                    + Vec2::from_angle(site.angle).rotate(if a == 0 {
                        Vec2::new(0.0, 18.0 * pixel)
                    } else {
                        Vec2::new(-42.0 * pixel, 0.0)
                    }),
                site.angle,
                match options.length_unit {
                    LengthUnitSystem::Metric => format!("{:.2} m", length / 100.0),
                    LengthUnitSystem::Imperial => format.format_length_cm(length),
                },
                None,
                14.0 * pixel,
                Color::from_rgb(0x368776),
                None,
                None,
                metrics,
            );
            self.primitives.last_mut().unwrap().source = None;
        }
    }

    pub fn dim_site_grid(&mut self, site: &sh3d_core::Site) {
        let mut result = Vec::new();
        for primitive in self.primitives.drain(..) {
            if primitive.layer != PlanLayer::Grid {
                result.push(primitive);
                continue;
            }
            let PrimitiveGeometry::Line { from_cm, to_cm } = primitive.geometry else {
                result.push(primitive);
                continue;
            };
            let a = site.local_point(from_cm);
            let b = site.local_point(to_cm);
            let delta = b - a;
            let half = Vec2::new(site.width, site.depth) * 0.5;
            let mut lo: f32 = 0.0;
            let mut hi: f32 = 1.0;
            for axis in 0..2 {
                if delta[axis].abs() < 1e-7 {
                    if a[axis].abs() > half[axis] {
                        hi = -1.0;
                        break;
                    }
                } else {
                    let t1 = (-half[axis] - a[axis]) / delta[axis];
                    let t2 = (half[axis] - a[axis]) / delta[axis];
                    lo = lo.max(t1.min(t2));
                    hi = hi.min(t1.max(t2));
                }
            }
            let spans = if lo <= hi {
                vec![(0.0, lo, true), (lo, hi, false), (hi, 1.0, true)]
            } else {
                vec![(0.0, 1.0, true)]
            };
            for (start, end, dim) in spans {
                if end - start < 1e-7 {
                    continue;
                }
                let mut p = primitive.clone();
                p.geometry = PrimitiveGeometry::Line {
                    from_cm: from_cm.lerp(to_cm, start),
                    to_cm: from_cm.lerp(to_cm, end),
                };
                if dim && let Some(stroke) = &mut p.style.stroke {
                    stroke.color.0 = (stroke.color.0 & 0x00ff_ffff) | 0x5000_0000;
                }
                result.push(p);
            }
        }
        self.primitives = result;
    }

    pub fn from_grid(viewport: PlanViewport, options: &PlanDisplayOptions) -> Self {
        let mut list = Self::default();
        list.push_grid_from_options(viewport, options);
        list
    }

    pub fn from_room_creation_feedback(
        room: &Room,
        viewport: PlanViewport,
        options: &PlanDisplayOptions,
        outline_color: Color,
    ) -> Self {
        let mut list = Self::default();
        let pixel_cm = 1.0 / viewport.pixels_per_centimeter;
        list.push_room(room, pixel_cm, false, None);
        let outline = list.primitives.last_mut().map(|shape| {
            shape.style.fill = Some(Color(0xC080_8080));
            shape.style.stroke = None;
            DrawPrimitive {
                layer: PlanLayer::RoomSelection,
                source: shape.source.clone(),
                style: DrawStyle::shape(
                    StyleRole::SelectionOutline,
                    None,
                    Some(StrokeStyle {
                        color: outline_color,
                        width_cm: 1.5 * pixel_cm,
                        cap: LineCap::Round,
                        join: LineJoin::Round,
                        dash_pattern_cm: Vec::new(),
                        dash_offset_cm: 0.0,
                    }),
                ),
                geometry: shape.geometry.clone(),
            }
        });
        list.push_room_text(
            room,
            pixel_cm,
            options
                .measurement_format
                .unwrap_or_else(|| PlanMeasurementFormat::for_unit_system(options.length_unit)),
            &WINDOWS_TAHOMA_FONT_METRICS,
        );
        if let Some(outline) = outline {
            list.push(outline);
        }
        debug_assert!(list.is_layer_ordered());
        list
    }

    pub fn from_dimension_lines(
        lines: &[DimensionLine],
        viewport: PlanViewport,
        options: &PlanDisplayOptions,
    ) -> Self {
        let mut list = Self {
            default_font_name: options.default_font_name.clone(),
            ..Self::default()
        };
        let pixel_cm = 1.0 / viewport.pixels_per_centimeter;
        let measurement_format = options
            .measurement_format
            .unwrap_or_else(|| PlanMeasurementFormat::for_unit_system(options.length_unit));
        for line in lines {
            list.push_dimension_line(
                line,
                pixel_cm,
                measurement_format,
                &WINDOWS_TAHOMA_FONT_METRICS,
            );
        }
        debug_assert!(list.is_layer_ordered());
        list
    }

    /// Furniture-only projection of the items currently dragged over the plan,
    /// mirroring `PlanComponent.paintDraggedItems`: feedback is painted with the
    /// very same furniture pass as dropped pieces, so a door or window previews
    /// with its wall part and sashes instead of its catalog thumbnail.
    ///
    /// `home` is only read to cut dragged doors and windows into the walls they
    /// are magnetized to; the dragged pieces themselves don't belong to it yet.
    pub fn from_dragged_furniture(
        home: &Home,
        pieces: &[HomePieceOfFurniture],
        viewport: PlanViewport,
        assets: Option<&ResolvedPlanAssets>,
    ) -> Self {
        let mut list = Self::default();
        let pixel_cm = 1.0 / viewport.pixels_per_centimeter;
        for piece in pieces.iter().filter(|piece| piece.visible) {
            list.push_furniture_tree(home, piece, pixel_cm, assets);
        }
        debug_assert!(list.is_layer_ordered());
        list
    }

    /// Convenience entry point for callers that don't maintain a decoded
    /// background cache yet.
    pub fn from_home_resolving_background(
        home: &Home,
        viewport: PlanViewport,
        options: &PlanDisplayOptions,
        resolver: &PlanBackgroundImageResolver,
    ) -> Result<Self, BackgroundImageError> {
        let background = resolver.resolve_for_home(home)?;
        Ok(Self::from_home_with_background(
            home, viewport, options, background,
        ))
    }

    pub fn background_image(&self) -> Option<&BackgroundImageDraw> {
        self.background_image.as_ref()
    }

    /// Iterates raster and vector payloads in Java paint order.
    pub fn entries(&self) -> impl Iterator<Item = PlanDisplayEntry<'_>> {
        self.background_image
            .iter()
            .map(PlanDisplayEntry::BackgroundImage)
            .chain(self.primitives.iter().map(PlanDisplayEntry::Primitive))
    }

    pub fn primitives(&self) -> &[DrawPrimitive] {
        &self.primitives
    }

    pub fn into_primitives(self) -> Vec<DrawPrimitive> {
        self.primitives
    }

    pub fn into_parts(self) -> (Option<BackgroundImageDraw>, Vec<DrawPrimitive>) {
        (self.background_image, self.primitives)
    }

    pub fn extend_model_bounds(&self, bounds: ModelRect) -> ModelRect {
        self.background_image
            .as_ref()
            .map_or(bounds, |draw| draw.image.extend_bounds(bounds))
    }

    /// Source-compatible bounds contribution for Java's shared decoded-image
    /// cache behavior. If no background was resolved, bounds are unchanged.
    pub fn extend_java_plan_bounds(
        &self,
        home: &Home,
        bounds: ModelRect,
    ) -> Result<ModelRect, BackgroundImageError> {
        self.background_image.as_ref().map_or(Ok(bounds), |draw| {
            draw.image.extend_java_plan_bounds(home, bounds)
        })
    }

    pub fn is_layer_ordered(&self) -> bool {
        let background_precedes_vectors = self.background_image.as_ref().is_none_or(|background| {
            self.primitives
                .first()
                .is_none_or(|first| background.layer <= first.layer)
        });
        background_precedes_vectors
            && self
                .primitives
                .windows(2)
                .all(|pair| pair[0].layer <= pair[1].layer)
    }

    /// Stable binary encoding for golden tests and renderer cache keys.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut writer = CanonicalWriter::default();
        writer.bytes.extend_from_slice(b"SH3D-PLAN-DL\0\x05");
        match &self.background_image {
            Some(background) => {
                writer.u8(1);
                writer.background_image(background);
            }
            None => writer.u8(0),
        }
        writer.u32(self.primitives.len() as u32);
        for primitive in &self.primitives {
            writer.primitive(primitive);
        }
        writer.bytes
    }

    /// Deterministic FNV-1a cache/golden hash (not a cryptographic digest).
    pub fn canonical_hash64(&self) -> u64 {
        self.canonical_bytes()
            .iter()
            .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
            })
    }

    pub(crate) fn push(&mut self, primitive: DrawPrimitive) {
        debug_assert!(
            self.primitives
                .last()
                .is_none_or(|previous| previous.layer <= primitive.layer)
        );
        self.primitives.push(primitive);
    }

    pub(crate) fn clear_last_primitive_source(&mut self) {
        if let Some(last) = self.primitives.last_mut() {
            last.source = None;
        }
    }

    fn push_grid_from_options(&mut self, viewport: PlanViewport, options: &PlanDisplayOptions) {
        if options.grid_visible {
            let grid_scale = options
                .grid_decision_pixels_per_centimeter
                .unwrap_or(viewport.pixels_per_centimeter);
            assert!(grid_scale.is_finite() && grid_scale > 0.0);
            self.push_grid(viewport, options.length_unit, grid_scale);
        }
    }

    fn push_grid(
        &mut self,
        viewport: PlanViewport,
        unit: LengthUnitSystem,
        grid_decision_scale: f32,
    ) {
        let spec = GridSpec::for_scale(grid_decision_scale, unit);
        let minor = DrawStyle::shape(
            StyleRole::GridMinor,
            None,
            Some(StrokeStyle::solid(Color::GRID, 0.5 / grid_decision_scale)),
        );
        let major = DrawStyle::shape(
            StyleRole::GridMajor,
            None,
            Some(StrokeStyle {
                join: LineJoin::Bevel,
                ..StrokeStyle::solid(Color::GRID, 1.5 / grid_decision_scale)
            }),
        );
        self.push_grid_lines(viewport.bounds_cm, spec.minor_step_cm, minor);
        if spec.major_step_cm != spec.minor_step_cm {
            self.push_grid_lines(viewport.bounds_cm, spec.major_step_cm, major);
        }
    }

    fn push_grid_lines(&mut self, bounds: ModelRect, step: f32, style: DrawStyle) {
        for x in grid_positions(bounds.min.x, bounds.max.x, step) {
            self.push(DrawPrimitive {
                layer: PlanLayer::Grid,
                source: None,
                style: style.clone(),
                geometry: PrimitiveGeometry::Line {
                    from_cm: Vec2::new(x, bounds.min.y),
                    to_cm: Vec2::new(x, bounds.max.y),
                },
            });
        }
        for y in grid_positions(bounds.min.y, bounds.max.y, step) {
            self.push(DrawPrimitive {
                layer: PlanLayer::Grid,
                source: None,
                style: style.clone(),
                geometry: PrimitiveGeometry::Line {
                    from_cm: Vec2::new(bounds.min.x, y),
                    to_cm: Vec2::new(bounds.max.x, y),
                },
            });
        }
    }

    fn push_compass(&mut self, compass_id: &ObjectId, compass: CompassDisplay) {
        let compass_source = PrimitiveSource {
            kind: PlanItemKind::Compass,
            id: compass_id.clone(),
        };
        let mut stroke = StrokeStyle::solid(Color::BLACK, compass.diameter_cm * 0.01);
        stroke.cap = LineCap::Square;
        self.push(DrawPrimitive {
            layer: PlanLayer::Compass,
            source: Some(compass_source.clone()),
            style: DrawStyle::shape(StyleRole::Compass, None, Some(stroke.clone())),
            geometry: PrimitiveGeometry::Circle {
                center_cm: compass.center_cm,
                radius_cm: compass.diameter_cm / 2.0,
            },
        });
        for (from, to) in [
            (Vec2::new(-0.60, 0.0), Vec2::new(-0.50, 0.0)),
            (Vec2::new(0.60, 0.0), Vec2::new(0.50, 0.0)),
            (Vec2::new(0.0, 0.60), Vec2::new(0.0, 0.50)),
        ] {
            self.push(DrawPrimitive {
                layer: PlanLayer::Compass,
                source: Some(compass_source.clone()),
                style: DrawStyle::shape(StyleRole::Compass, None, Some(stroke.clone())),
                geometry: PrimitiveGeometry::Line {
                    from_cm: compass_point(compass, from * compass.diameter_cm),
                    to_cm: compass_point(compass, to * compass.diameter_cm),
                },
            });
        }
        self.push(DrawPrimitive {
            layer: PlanLayer::Compass,
            source: Some(compass_source.clone()),
            style: DrawStyle::shape(StyleRole::Compass, Some(Color::BLACK), None),
            geometry: PrimitiveGeometry::Circle {
                center_cm: compass.center_cm,
                radius_cm: compass.diameter_cm * 0.02,
            },
        });
        let needle = [
            Vec2::new(0.0, -0.47),
            Vec2::new(0.15, 0.46),
            Vec2::new(0.0, 0.32),
            Vec2::new(-0.15, 0.46),
        ]
        .into_iter()
        .map(|point| compass_point(compass, point * compass.diameter_cm))
        .collect();
        let mut glyph_stroke = StrokeStyle::solid(Color::BLACK, compass.diameter_cm * 0.03);
        glyph_stroke.cap = LineCap::Square;
        self.push(DrawPrimitive {
            layer: PlanLayer::Compass,
            source: Some(compass_source.clone()),
            style: DrawStyle::shape(StyleRole::Compass, None, Some(glyph_stroke.clone())),
            geometry: PrimitiveGeometry::Polyline {
                points_cm: needle,
                closed: true,
            },
        });
        let north = [
            Vec2::new(-0.07, -0.55),
            Vec2::new(-0.07, -0.69),
            Vec2::new(0.07, -0.56),
            Vec2::new(0.07, -0.70),
        ]
        .into_iter()
        .map(|point| compass_point(compass, point * compass.diameter_cm))
        .collect();
        self.push(DrawPrimitive {
            layer: PlanLayer::Compass,
            source: Some(compass_source),
            style: DrawStyle::shape(StyleRole::Compass, None, Some(glyph_stroke)),
            geometry: PrimitiveGeometry::Polyline {
                points_cm: north,
                closed: false,
            },
        });
    }

    fn push_room(
        &mut self,
        room: &Room,
        pixel_cm: f32,
        colored_or_textured: bool,
        floor_image: Option<&Arc<PlanRasterImage>>,
    ) {
        if room.points.len() >= 3 {
            let raster_fill = if colored_or_textured && room.floor_visible {
                room.floor_texture.as_ref().and_then(|texture| {
                    floor_image.map(|image| room_texture_fill(room, texture, Arc::clone(image)))
                })
            } else {
                None
            };
            let fill = if colored_or_textured && room.floor_visible {
                room.floor_color
                    .map(Color::from_rgb)
                    .or_else(|| raster_fill.is_none().then_some(Color::ROOM))
            } else {
                Some(Color::ROOM)
            };
            let mut style = DrawStyle::shape(
                if raster_fill.is_some() {
                    StyleRole::RoomFloorTexture
                } else {
                    StyleRole::Room
                },
                fill,
                Some(StrokeStyle::solid(Color::BLACK, pixel_cm)),
            );
            style.raster_fill = raster_fill;
            self.push(DrawPrimitive {
                layer: PlanLayer::Rooms,
                source: Some(source(PlanItemKind::Room, &room.id)),
                style,
                geometry: PrimitiveGeometry::Polygon {
                    points_cm: room.points.clone(),
                },
            });
        }
    }

    /// Java's `paintOtherLevels`: adjacent structure is a faint reference,
    /// never furniture, editable plan content, or a hit-test target.
    fn push_other_levels(
        &mut self,
        home: &Home,
        selected: Option<&Level>,
        opacity: f32,
        pixel_cm: f32,
    ) {
        use geo::{BooleanOps, LineString, MultiPolygon, Polygon};
        let Some(selected) = selected else {
            return;
        };
        let Some(first) = home.levels.first() else {
            return;
        };
        let ground = first.elevation == selected.elevation;
        let elevation = if ground {
            home.levels
                .iter()
                .find(|level| level.elevation > selected.elevation)
                .map(|level| level.elevation)
        } else {
            home.levels
                .iter()
                .rev()
                .find(|level| level.elevation < selected.elevation)
                .map(|level| level.elevation)
        };
        let Some(elevation) = elevation else {
            return;
        };
        let adjacent = |id: Option<&ObjectId>| {
            id.and_then(|id| find_level(home, id))
                .is_some_and(|level| level.viewable && level.elevation == elevation)
        };
        let alpha = ((opacity.clamp(0.0, 1.0) * 255.0).round() as u32) << 24;
        for role in [StyleRole::Room, StyleRole::Wall] {
            let polygons = if role == StyleRole::Room {
                home.rooms
                    .iter()
                    .filter(|room| {
                        adjacent(room.level_id.as_ref())
                            && if ground {
                                room.floor_visible
                            } else {
                                room.ceiling_visible
                            }
                    })
                    .map(|room| room.points.clone())
                    .collect::<Vec<_>>()
            } else {
                home.walls
                    .iter()
                    .filter(|wall| {
                        adjacent(wall.level_id.as_ref())
                            && !wall_is_viewable(home, wall, Some(selected))
                    })
                    .map(|wall| wall_polygon(home, wall))
                    .collect()
            };
            let mut area = MultiPolygon::<f64>::new(Vec::new());
            for points in polygons.into_iter().filter(|points| points.len() >= 3) {
                let ring = LineString::from(
                    points
                        .iter()
                        .map(|point| (f64::from(point.x), f64::from(point.y)))
                        .collect::<Vec<_>>(),
                );
                area = area.union(&MultiPolygon::new(vec![Polygon::new(ring, Vec::new())]));
            }
            for polygon in area.0 {
                let mut coordinates = Vec::new();
                let mut holes = Vec::new();
                let mut contours = Vec::new();
                for (index, ring) in std::iter::once(polygon.exterior())
                    .chain(polygon.interiors())
                    .enumerate()
                {
                    if index > 0 {
                        holes.push(coordinates.len() / 2);
                    }
                    let points = ring
                        .0
                        .iter()
                        .take(ring.0.len().saturating_sub(1))
                        .map(|point| Vec2::new(point.x as f32, point.y as f32))
                        .collect::<Vec<_>>();
                    for point in &points {
                        coordinates.extend([f64::from(point.x), f64::from(point.y)]);
                    }
                    contours.push(points);
                }
                if let Ok(indices) = earcutr::earcut(&coordinates, &holes, 2) {
                    for triangle in indices.chunks_exact(3) {
                        self.push(DrawPrimitive {
                            layer: PlanLayer::OtherLevels,
                            source: None,
                            style: DrawStyle::shape(
                                role,
                                Some(Color(
                                    alpha
                                        | if role == StyleRole::Room {
                                            0x808080
                                        } else {
                                            0xF0F0F0
                                        },
                                )),
                                None,
                            ),
                            geometry: PrimitiveGeometry::Polygon {
                                points_cm: triangle
                                    .iter()
                                    .map(|index| {
                                        Vec2::new(
                                            coordinates[index * 2] as f32,
                                            coordinates[index * 2 + 1] as f32,
                                        )
                                    })
                                    .collect(),
                            },
                        });
                    }
                }
                if role == StyleRole::Wall {
                    for points_cm in contours {
                        // Boolean unions can leave almost coincident vertices.
                        // Separate edges avoid unbounded miters at those joins.
                        for (from_cm, to_cm) in points_cm
                            .iter()
                            .zip(points_cm.iter().cycle().skip(1))
                            .take(points_cm.len())
                        {
                            self.push(DrawPrimitive {
                                layer: PlanLayer::OtherLevels,
                                source: None,
                                style: DrawStyle::shape(
                                    role,
                                    None,
                                    Some(StrokeStyle::solid(Color(alpha), pixel_cm)),
                                ),
                                geometry: PrimitiveGeometry::Line {
                                    from_cm: *from_cm,
                                    to_cm: *to_cm,
                                },
                            });
                        }
                    }
                }
            }
        }
    }

    /// `PlanComponent.paintWalls`: walls sharing a pattern are merged into
    /// one `Area`, filled with that pattern and outlined once, so joined
    /// walls show no seam. Each wall still owns a filled polygon primitive for
    /// hit testing and selection; only the outline comes from the union.
    fn push_walls<'a>(
        &mut self,
        home: &Home,
        walls: impl IntoIterator<Item = &'a Wall>,
        pixel_cm: f32,
        default_pattern: &str,
    ) {
        // Java's `LinkedHashMap` keeps first-seen pattern order.
        let mut groups: Vec<(&str, Vec<Vec<Vec2>>)> = Vec::new();
        for wall in walls {
            let points = wall_polygon(home, wall);
            if points.len() < 3 {
                continue;
            }
            let pattern = effective_wall_pattern(wall.pattern.as_deref(), default_pattern);
            let mut style = DrawStyle::shape(StyleRole::Wall, Some(Color::WALL), None);
            style.raster_fill =
                wall_pattern_image(pattern).map(|image| wall_pattern_fill(image, pixel_cm));
            self.push(DrawPrimitive {
                layer: PlanLayer::Walls,
                source: Some(source(PlanItemKind::Wall, &wall.id)),
                style,
                geometry: PrimitiveGeometry::Polygon {
                    points_cm: points.clone(),
                },
            });
            match groups.iter_mut().find(|(name, _)| *name == pattern) {
                Some((_, polygons)) => polygons.push(points),
                None => groups.push((pattern, vec![points])),
            }
        }
        for (_, polygons) in groups {
            for ring in union_polygon_rings(polygons) {
                self.push(DrawPrimitive {
                    layer: PlanLayer::Walls,
                    source: None,
                    style: DrawStyle::shape(
                        StyleRole::Wall,
                        None,
                        Some(StrokeStyle::solid(Color::BLACK, pixel_cm)),
                    ),
                    geometry: PrimitiveGeometry::Polyline {
                        points_cm: ring,
                        closed: true,
                    },
                });
            }
        }
    }

    /// Paints only `walls`, joined among themselves, the way Java shows the
    /// walls it has already added to the home while a wall gesture is still
    /// in progress. Grid, compass and other home content are left out.
    pub fn from_walls(
        walls: &[Wall],
        viewport: PlanViewport,
        options: &PlanDisplayOptions,
    ) -> Self {
        let mut list = Self::default();
        let mut home = Home::default();
        home.walls = walls.to_vec();
        let pixel_cm = 1.0 / viewport.pixels_per_centimeter;
        list.push_walls(&home, &home.walls, pixel_cm, &options.wall_pattern);
        debug_assert!(list.is_layer_ordered());
        list
    }

    fn push_furniture_tree(
        &mut self,
        home: &Home,
        piece: &HomePieceOfFurniture,
        pixel_cm: f32,
        assets: Option<&ResolvedPlanAssets>,
    ) {
        if !piece.plan_visible() {
            return;
        }
        if matches!(piece.kind, sh3d_core::FurnitureKind::Group) || !piece.children.is_empty() {
            for child in &piece.children {
                if child.visible {
                    self.push_furniture_tree(home, child, pixel_cm, assets);
                }
            }
            return;
        }
        let resolved = assets.and_then(|assets| assets.furniture(&piece.id));
        if let sh3d_core::FurnitureKind::DoorOrWindow(door) = &piece.kind {
            self.push_door_or_window(home, piece, door, pixel_cm, resolved);
        } else {
            self.push_furniture(piece, pixel_cm, resolved);
        }
    }

    fn push_furniture(
        &mut self,
        piece: &HomePieceOfFurniture,
        pixel_cm: f32,
        resolved: Option<&ResolvedFurniturePlanImage>,
    ) {
        let mut style = if resolved.is_some() {
            DrawStyle::shape(
                StyleRole::FurniturePlanImage,
                None,
                Some(StrokeStyle::solid(Color(0x5500_0000), pixel_cm)),
            )
        } else {
            DrawStyle::shape(
                StyleRole::Furniture,
                Some(piece.color.map_or(Color::FURNITURE, Color::from_rgb)),
                Some(StrokeStyle::solid(Color::BLACK, pixel_cm)),
            )
        };
        style.raster_fill =
            resolved.map(|resolved| furniture_raster_fill(piece, resolved, pixel_cm));
        self.push(DrawPrimitive {
            layer: PlanLayer::Furniture,
            source: Some(source(PlanItemKind::Furniture, &piece.id)),
            style,
            geometry: PrimitiveGeometry::Polygon {
                points_cm: furniture_points(piece).to_vec(),
            },
        });
    }

    fn push_door_or_window(
        &mut self,
        home: &Home,
        piece: &HomePieceOfFurniture,
        door: &sh3d_core::DoorOrWindowData,
        pixel_cm: f32,
        resolved: Option<&ResolvedFurniturePlanImage>,
    ) {
        let piece_source = source(PlanItemKind::Furniture, &piece.id);
        if door.wall_cut_out_on_both_sides {
            for points_cm in door_wall_cutout_polygons(home, piece, door) {
                self.push(DrawPrimitive {
                    layer: PlanLayer::Furniture,
                    source: Some(piece_source.clone()),
                    style: DrawStyle::shape(
                        StyleRole::DoorWindowCutout,
                        Some(Color::FURNITURE),
                        Some(StrokeStyle::solid(Color::BLACK, pixel_cm)),
                    ),
                    geometry: PrimitiveGeometry::Polygon { points_cm },
                });
            }
        }
        for sash in &door.sashes {
            self.push(DrawPrimitive {
                layer: PlanLayer::Furniture,
                source: Some(piece_source.clone()),
                style: DrawStyle::shape(
                    StyleRole::DoorWindowSash,
                    None,
                    Some(StrokeStyle::solid(Color::BLACK, pixel_cm)),
                ),
                geometry: PrimitiveGeometry::Polyline {
                    points_cm: door_sash_points(piece, sash),
                    closed: true,
                },
            });
        }
        let wall_part = door_wall_part_points(piece, door, true);
        let catalog_icon =
            resolved.filter(|resolved| resolved.kind == FurniturePlanImageKind::CatalogIcon);
        let mut style = DrawStyle::shape(
            if catalog_icon.is_some() {
                StyleRole::FurniturePlanImage
            } else {
                StyleRole::Furniture
            },
            Some(Color::FURNITURE),
            Some(StrokeStyle::solid(Color::BLACK, pixel_cm)),
        );
        style.raster_fill =
            catalog_icon.map(|resolved| catalog_icon_raster_fill(piece, door, resolved, pixel_cm));
        self.push(DrawPrimitive {
            layer: PlanLayer::Furniture,
            source: Some(piece_source.clone()),
            style,
            geometry: PrimitiveGeometry::Polygon {
                points_cm: wall_part,
            },
        });
        self.push(DrawPrimitive {
            layer: PlanLayer::Furniture,
            source: Some(piece_source),
            style: DrawStyle::shape(
                StyleRole::FurnitureOutline,
                None,
                Some(StrokeStyle::solid(Color(0x5500_0000), pixel_cm)),
            ),
            geometry: PrimitiveGeometry::Polygon {
                points_cm: furniture_points(piece).to_vec(),
            },
        });
    }

    fn push_furniture_names(
        &mut self,
        piece: &HomePieceOfFurniture,
        show_all: bool,
        metrics_provider: &dyn PlanFontMetricsProvider,
    ) {
        if !piece.visible {
            return;
        }
        for child in &piece.children {
            self.push_furniture_names(child, show_all, metrics_provider);
        }
        if show_all || piece.name_visible {
            let name = piece.name.trim();
            if !name.is_empty() {
                self.push_text(
                    PlanLayer::FurnitureText,
                    source(PlanItemKind::Furniture, &piece.id),
                    StyleRole::FurnitureName,
                    Vec2::new(piece.x + piece.name_x_offset, piece.y + piece.name_y_offset),
                    piece.name_angle,
                    name.to_owned(),
                    piece.name_style.as_ref(),
                    18.0,
                    Color::BLACK,
                    None,
                    None,
                    metrics_provider,
                );
            }
        }
    }

    fn push_polyline(&mut self, polyline: &Polyline) {
        if polyline.points.len() >= 2 {
            let points = polyline_points(polyline);
            let color = Color::from_rgb(polyline.color);
            let dash_pattern_cm = polyline_dash_pattern(polyline)
                .into_iter()
                .map(|dash| dash * polyline.thickness)
                .collect::<Vec<_>>();
            let dash_offset_cm = dash_pattern_cm.iter().sum::<f32>() * polyline.dash_offset;
            let stroke = StrokeStyle {
                color,
                width_cm: polyline.thickness,
                cap: polyline_cap(polyline.cap_style),
                join: polyline_join(polyline.join_style),
                dash_pattern_cm,
                dash_offset_cm,
            };
            let polyline_source = source(PlanItemKind::Polyline, &polyline.id);
            self.push(DrawPrimitive {
                layer: PlanLayer::Polylines,
                source: Some(polyline_source.clone()),
                style: DrawStyle::shape(StyleRole::Polyline, None, Some(stroke)),
                geometry: PrimitiveGeometry::Polyline {
                    points_cm: points.clone(),
                    closed: polyline.closed_path,
                },
            });
            if points.len() >= 2 {
                let arrow_delta = if polyline.cap_style == PolylineCapStyle::Butt {
                    0.0
                } else {
                    polyline.thickness / 2.0
                };
                let start = points[0];
                let second = points[1];
                self.push_polyline_arrow(
                    polyline_source.clone(),
                    polyline.start_arrow_style,
                    start,
                    (start.y - second.y).atan2(start.x - second.x),
                    polyline.thickness,
                    arrow_delta,
                    color,
                );
                let end = points[points.len() - 1];
                let before_end = points[points.len() - 2];
                self.push_polyline_arrow(
                    polyline_source,
                    polyline.end_arrow_style,
                    end,
                    (end.y - before_end.y).atan2(end.x - before_end.x),
                    polyline.thickness,
                    arrow_delta,
                    color,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_polyline_arrow(
        &mut self,
        arrow_source: PrimitiveSource,
        arrow_style: PolylineArrowStyle,
        point: Vec2,
        angle: f32,
        thickness: f32,
        arrow_delta: f32,
        color: Color,
    ) {
        if arrow_style == PolylineArrowStyle::None {
            return;
        }
        let scale = thickness.powf(0.66) * 2.0;
        let transform = |local: Vec2| point + rotate(local * scale + Vec2::X * arrow_delta, angle);
        let (geometry, fill, stroke) = match arrow_style {
            PolylineArrowStyle::None => return,
            PolylineArrowStyle::Disc => (
                PrimitiveGeometry::Circle {
                    center_cm: transform(Vec2::new(-1.5, 0.0)),
                    radius_cm: 2.0 * scale,
                },
                Some(color),
                None,
            ),
            PolylineArrowStyle::Open => {
                let open_scale = 0.9;
                let points_cm = [Vec2::new(-5.0, -2.0), Vec2::ZERO, Vec2::new(-5.0, 2.0)]
                    .into_iter()
                    .map(|point| transform(point * open_scale))
                    .collect();
                (
                    PrimitiveGeometry::Polyline {
                        points_cm,
                        closed: false,
                    },
                    None,
                    Some(StrokeStyle::solid(color, thickness)),
                )
            }
            PolylineArrowStyle::Delta => {
                let points_cm = [Vec2::new(-5.0, -2.0), Vec2::ZERO, Vec2::new(-5.0, 2.0)]
                    .into_iter()
                    .map(|point| transform(point + Vec2::X * 1.65))
                    .collect();
                (PrimitiveGeometry::Polygon { points_cm }, Some(color), None)
            }
        };
        self.push(DrawPrimitive {
            layer: PlanLayer::Polylines,
            source: Some(arrow_source),
            style: DrawStyle::shape(StyleRole::PolylineArrow, fill, stroke),
            geometry,
        });
    }

    fn push_dimension_line(
        &mut self,
        line: &DimensionLine,
        pixel_cm: f32,
        measurement_format: PlanMeasurementFormat,
        metrics_provider: &dyn PlanFontMetricsProvider,
    ) {
        let start = Vec2::new(line.x_start, line.y_start);
        let end = Vec2::new(line.x_end, line.y_end);
        let delta_elevation = line.elevation_end - line.elevation_start;
        let length = (end.distance_squared(start) + delta_elevation * delta_elevation).sqrt();
        if !length.is_finite() || length <= f32::EPSILON {
            return;
        }
        let elevation_dimension = start == end && delta_elevation != 0.0;
        let angle = if elevation_dimension {
            line.pitch.rem_euclid(2.0 * std::f32::consts::PI)
        } else {
            (end.y - start.y).atan2(end.x - start.x)
        };
        let direction = Vec2::new(angle.cos(), angle.sin());
        let normal = Vec2::new(-direction.y, direction.x);
        let measured_start = start + normal * line.offset;
        let measured_end = measured_start + direction * length;
        let line_source = source(PlanItemKind::DimensionLine, &line.id);
        let color = line.color.map_or(Color::BLACK, Color::from_rgb);
        let extension_style = DrawStyle::shape(
            StyleRole::Dimension,
            None,
            Some(StrokeStyle::solid(color, pixel_cm)),
        );
        let horizontal = line.elevation_start == line.elevation_end;
        if horizontal {
            let mark_scale = line.end_mark_size / 10.0;
            let dimension_style = DrawStyle::shape(
                StyleRole::Dimension,
                None,
                Some(StrokeStyle::solid(color, pixel_cm / mark_scale)),
            );
            self.push_dimension_primitive(
                line_source.clone(),
                dimension_style,
                PrimitiveGeometry::Line {
                    from_cm: measured_start,
                    to_cm: measured_end,
                },
            );
            for (from, to) in [(start, measured_start), (end, measured_end)] {
                self.push_dimension_primitive(
                    line_source.clone(),
                    extension_style.clone(),
                    PrimitiveGeometry::Line {
                        from_cm: from,
                        to_cm: to,
                    },
                );
            }
            let half_mark = line.end_mark_size / 2.0;
            for point in [measured_start, measured_end] {
                for (local_from, local_to) in [
                    (
                        Vec2::new(-half_mark, half_mark),
                        Vec2::new(half_mark, -half_mark),
                    ),
                    (Vec2::new(0.0, half_mark), Vec2::new(0.0, -half_mark)),
                ] {
                    self.push_dimension_primitive(
                        line_source.clone(),
                        extension_style.clone(),
                        PrimitiveGeometry::Line {
                            from_cm: point + rotate(local_from, angle),
                            to_cm: point + rotate(local_to, angle),
                        },
                    );
                }
            }
            let text_value = measurement_format.format_length_cm(length);
            let mut text_style = DrawStyle::text(
                StyleRole::DimensionText,
                line.length_style.as_ref(),
                self.default_font_name.as_deref(),
                18.0,
                color,
                None,
                Some(line.pitch),
                &text_value,
                metrics_provider,
            );
            // `paintDimensionLines` calls drawString directly: TextStyle
            // alignment is ignored and its primitive anchor is a left baseline.
            let text = text_style.text.as_mut().expect("text style");
            text.align = TextAlign::Left;
            text.layout = PlanTextLayout::java(
                &text_value,
                &PlanFontRequest {
                    family: text.font_name.clone(),
                    size: text.size_cm,
                    bold: text.bold,
                    italic: text.italic,
                },
                TextAlign::Left,
                false,
                metrics_provider,
            );
            let text_width = text.layout.lines.first().map_or(0.0, |line| line.width);
            let baseline_local = Vec2::new(
                (length - text_width) / 2.0,
                if line.offset <= 0.0 {
                    -text.layout.metrics.descent - 1.0
                } else {
                    text.layout.metrics.ascent + 1.0
                },
            );
            self.push(DrawPrimitive {
                layer: PlanLayer::DimensionLines,
                source: Some(line_source.clone()),
                style: text_style,
                geometry: PrimitiveGeometry::Text {
                    position_cm: measured_start + rotate(baseline_local, angle),
                    angle_radians: angle,
                    value: text_value,
                },
            });
        } else {
            self.push_dimension_primitive(
                line_source.clone(),
                DrawStyle::shape(
                    StyleRole::Dimension,
                    None,
                    Some(StrokeStyle::solid(color, pixel_cm)),
                ),
                PrimitiveGeometry::Circle {
                    center_cm: measured_start,
                    radius_cm: line.end_mark_size / 2.0,
                },
            );
            self.push_dimension_primitive(
                line_source.clone(),
                DrawStyle::shape(StyleRole::Dimension, Some(color), None),
                PrimitiveGeometry::Circle {
                    center_cm: measured_start,
                    radius_cm: line.end_mark_size * 0.15,
                },
            );
            if line.offset.abs() > line.end_mark_size / 2.0 {
                let sign = line.offset.signum();
                self.push_dimension_primitive(
                    line_source,
                    extension_style,
                    PrimitiveGeometry::Line {
                        from_cm: start,
                        to_cm: measured_start - normal * (line.end_mark_size / 2.0 * sign),
                    },
                );
            }
        }
    }

    fn push_dimension_primitive(
        &mut self,
        line_source: PrimitiveSource,
        style: DrawStyle,
        geometry: PrimitiveGeometry,
    ) {
        self.push(DrawPrimitive {
            layer: PlanLayer::DimensionLines,
            source: Some(line_source),
            style,
            geometry,
        });
    }

    fn push_room_text(
        &mut self,
        room: &Room,
        _pixel_cm: f32,
        measurement_format: PlanMeasurementFormat,
        metrics_provider: &dyn PlanFontMetricsProvider,
    ) {
        let Some(center) = polygon_bounds_center(&room.points) else {
            return;
        };
        if let Some(name) = room
            .name
            .as_ref()
            .map(|name| name.trim())
            .filter(|name| !name.is_empty())
        {
            self.push_text(
                PlanLayer::RoomText,
                source(PlanItemKind::Room, &room.id),
                StyleRole::RoomName,
                center + Vec2::new(room.name_x_offset, room.name_y_offset),
                room.name_angle,
                name.to_owned(),
                room.name_style.as_ref(),
                24.0,
                Color::BLACK,
                None,
                None,
                metrics_provider,
            );
        }
        let area = polygon_area(&room.points);
        if room.area_visible && area > 0.01 {
            self.push_text(
                PlanLayer::RoomText,
                source(PlanItemKind::Room, &room.id),
                StyleRole::RoomArea,
                center + Vec2::new(room.area_x_offset, room.area_y_offset),
                room.area_angle,
                measurement_format.format_area_cm2(area),
                room.area_style.as_ref(),
                24.0,
                Color::BLACK,
                None,
                None,
                metrics_provider,
            );
        }
    }

    fn push_label(
        &mut self,
        label: &Label,
        _pixel_cm: f32,
        metrics_provider: &dyn PlanFontMetricsProvider,
    ) {
        self.push_text(
            PlanLayer::Labels,
            source(PlanItemKind::Label, &label.id),
            StyleRole::Label,
            Vec2::new(label.x, label.y),
            label.angle,
            label.text.clone(),
            label.style.as_ref(),
            18.0,
            label.color.map_or(Color::BLACK, Color::from_rgb),
            label.outline_color.map(Color::from_rgb),
            label.pitch,
            metrics_provider,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_text(
        &mut self,
        layer: PlanLayer,
        source: PrimitiveSource,
        role: StyleRole,
        position_cm: Vec2,
        angle_radians: f32,
        value: String,
        model_style: Option<&ModelTextStyle>,
        default_size_cm: f32,
        color: Color,
        outline_color: Option<Color>,
        pitch_radians: Option<f32>,
        metrics_provider: &dyn PlanFontMetricsProvider,
    ) {
        self.push(DrawPrimitive {
            layer,
            source: Some(source),
            style: DrawStyle::text(
                role,
                model_style,
                self.default_font_name.as_deref(),
                default_size_cm,
                color,
                outline_color,
                pitch_radians,
                &value,
                metrics_provider,
            ),
            geometry: PrimitiveGeometry::Text {
                position_cm,
                angle_radians,
                value,
            },
        });
    }
}

fn room_texture_fill(
    room: &Room,
    texture: &sh3d_core::HomeTexture,
    image: Arc<PlanRasterImage>,
) -> PlanRasterFill {
    let (origin_cm, mut x_axis_cm, y_axis_cm) = if texture.fitting_area {
        let mut min = room.points[0];
        let mut max = min;
        for point in &room.points[1..] {
            min = min.min(*point);
            max = max.max(*point);
        }
        (
            min,
            Vec2::new(max.x - min.x, 0.0),
            Vec2::new(0.0, max.y - min.y),
        )
    } else {
        let width = if texture.width > 0.0 {
            texture.width
        } else {
            100.0
        };
        let height = if texture.height > 0.0 {
            texture.height
        } else {
            100.0
        };
        let scale = texture.scale.abs().max(f32::EPSILON);
        (
            Vec2::new(
                texture.x_offset * width * scale,
                -texture.y_offset * height * scale,
            ),
            rotate(Vec2::new(width * scale, 0.0), texture.angle),
            rotate(Vec2::new(0.0, height * scale), texture.angle),
        )
    };
    if !texture.left_to_right_oriented {
        x_axis_cm = -x_axis_cm;
    }
    PlanRasterFill {
        image,
        origin_cm,
        x_axis_cm,
        y_axis_cm,
        repeat: RasterRepeat::Repeat,
        opacity: 0.75,
        interpolation: ImageInterpolation::Bilinear,
        tint: None,
    }
}

/// `PlanComponent.getWallPaint`: a `TexturePaint` anchored at the model origin
/// whose tile is always `10 / planScale` centimetres, i.e. 10 screen pixels.
fn wall_pattern_fill(image: Arc<PlanRasterImage>, pixel_cm: f32) -> PlanRasterFill {
    let tile_cm = WALL_PATTERN_TILE_PX as f32 * pixel_cm;
    PlanRasterFill {
        image,
        origin_cm: Vec2::ZERO,
        x_axis_cm: Vec2::new(tile_cm, 0.0),
        y_axis_cm: Vec2::new(0.0, tile_cm),
        repeat: RasterRepeat::Repeat,
        opacity: 1.0,
        interpolation: ImageInterpolation::Nearest,
        tint: Some(Color::BLACK),
    }
}

fn furniture_raster_fill(
    piece: &HomePieceOfFurniture,
    resolved: &ResolvedFurniturePlanImage,
    pixel_cm: f32,
) -> PlanRasterFill {
    if resolved.kind == FurniturePlanImageKind::CatalogIcon {
        return catalog_icon_fill(piece, resolved, pixel_cm, piece.depth);
    }
    let width = piece.width_in_plan.unwrap_or(piece.width);
    let depth = piece.depth_in_plan.unwrap_or(piece.depth);
    let mirror = piece.model_mirrored && piece.roll == 0.0;
    let x_axis_cm = rotate(
        Vec2::new(if mirror { -width } else { width }, 0.0),
        piece.angle,
    );
    let y_axis_cm = rotate(Vec2::new(0.0, depth), piece.angle);
    let center = Vec2::new(piece.x, piece.y);
    PlanRasterFill {
        image: Arc::clone(&resolved.image),
        origin_cm: center - (x_axis_cm + y_axis_cm) / 2.0,
        x_axis_cm,
        y_axis_cm,
        repeat: RasterRepeat::Clamp,
        opacity: 1.0,
        interpolation: ImageInterpolation::Bilinear,
        tint: None,
    }
}

fn catalog_icon_raster_fill(
    piece: &HomePieceOfFurniture,
    door: &sh3d_core::DoorOrWindowData,
    resolved: &ResolvedFurniturePlanImage,
    pixel_cm: f32,
) -> PlanRasterFill {
    catalog_icon_fill(piece, resolved, pixel_cm, piece.depth * door.wall_thickness)
}

fn catalog_icon_fill(
    piece: &HomePieceOfFurniture,
    resolved: &ResolvedFurniturePlanImage,
    pixel_cm: f32,
    depth: f32,
) -> PlanRasterFill {
    let scale = pixel_cm.min(
        piece.width_in_plan.unwrap_or(piece.width).min(depth)
            / resolved.image.height_px.max(1) as f32,
    );
    let width = resolved.image.width_px as f32 * scale;
    let height = resolved.image.height_px as f32 * scale;
    let x_axis_cm = Vec2::new(if piece.model_mirrored { -width } else { width }, 0.0);
    let y_axis_cm = Vec2::new(0.0, height);
    let center = Vec2::new(piece.x, piece.y);
    PlanRasterFill {
        image: Arc::clone(&resolved.image),
        origin_cm: center - (x_axis_cm + y_axis_cm) / 2.0,
        x_axis_cm,
        y_axis_cm,
        repeat: RasterRepeat::Clamp,
        opacity: 1.0,
        interpolation: ImageInterpolation::Bilinear,
        tint: None,
    }
}

#[derive(Clone, Copy)]
struct LocalRect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

fn door_local_rect(
    piece: &HomePieceOfFurniture,
    door: &sh3d_core::DoorOrWindowData,
    only_wall_part: bool,
) -> LocalRect {
    let wall_thickness = piece.depth
        * if only_wall_part {
            door.wall_thickness
        } else {
            1.0
        };
    let wall_distance = piece.depth
        * if only_wall_part {
            door.wall_distance
        } else {
            0.0
        };
    let mut wall_width = door.wall_width * piece.width;
    let mut x = -piece.width / 2.0
        + if piece.model_mirrored {
            (1.0 - door.wall_left - door.wall_width) * piece.width
        } else {
            door.wall_left * piece.width
        };
    if let Some((bounds_x, bounds_width)) = door
        .cut_out_shape
        .as_deref()
        .and_then(svg_horizontal_bounds)
        .filter(|(_, width)| *width > 0.0)
    {
        x += if piece.model_mirrored {
            (1.0 - bounds_x - bounds_width) * wall_width
        } else {
            bounds_x * wall_width
        };
        wall_width *= bounds_width;
    }
    LocalRect {
        x,
        y: -piece.depth / 2.0 + wall_distance,
        width: wall_width,
        height: wall_thickness,
    }
}

fn door_wall_part_points(
    piece: &HomePieceOfFurniture,
    door: &sh3d_core::DoorOrWindowData,
    only_wall_part: bool,
) -> Vec<Vec2> {
    let rectangle = door_local_rect(piece, door, only_wall_part);
    rect_points_local(rectangle)
        .into_iter()
        .map(|point| Vec2::new(piece.x, piece.y) + rotate(point, piece.angle))
        .collect()
}

fn rect_points_local(rectangle: LocalRect) -> [Vec2; 4] {
    [
        Vec2::new(rectangle.x, rectangle.y),
        Vec2::new(rectangle.x + rectangle.width, rectangle.y),
        Vec2::new(
            rectangle.x + rectangle.width,
            rectangle.y + rectangle.height,
        ),
        Vec2::new(rectangle.x, rectangle.y + rectangle.height),
    ]
}

fn door_sash_points(piece: &HomePieceOfFurniture, sash: &sh3d_core::Sash) -> Vec<Vec2> {
    const STEPS: usize = 24;
    let sign = if piece.model_mirrored { -1.0 } else { 1.0 };
    let center = Vec2::new(
        sign * -piece.width / 2.0 + sign * sash.x_axis * piece.width,
        -piece.depth / 2.0 + sash.y_axis * piece.depth,
    );
    let radius = sash.width * piece.width;
    let start = if piece.model_mirrored {
        std::f32::consts::PI - sash.start_angle
    } else {
        sash.start_angle
    };
    let extent = sign * (sash.end_angle - sash.start_angle);
    let mut points = Vec::with_capacity(STEPS + 2);
    for step in 0..=STEPS {
        let angle = start + extent * step as f32 / STEPS as f32;
        let local = center + Vec2::new(angle.cos(), -angle.sin()) * radius;
        points.push(Vec2::new(piece.x, piece.y) + rotate(local, piece.angle));
    }
    points.push(Vec2::new(piece.x, piece.y) + rotate(center, piece.angle));
    points
}

fn door_wall_cutout_polygons(
    home: &Home,
    piece: &HomePieceOfFurniture,
    door: &sh3d_core::DoorOrWindowData,
) -> Vec<Vec<Vec2>> {
    let full = door_local_rect(piece, door, false);
    let mut result = Vec::new();
    for wall in &home.walls {
        if wall.level_id != piece.level_id || !piece_is_parallel_to_wall(piece, wall) {
            continue;
        }
        let clip = LocalRect {
            x: full.x,
            y: full.y - 2.0 * wall.thickness,
            width: full.width,
            height: full.width + 4.0 * wall.thickness,
        };
        let local_wall = wall_polygon(home, wall)
            .into_iter()
            .map(|point| rotate(point - Vec2::new(piece.x, piece.y), -piece.angle))
            .collect::<Vec<_>>();
        let clipped = clip_polygon_to_rect(local_wall, clip);
        if clipped.len() >= 3 {
            result.push(
                clipped
                    .into_iter()
                    .map(|point| Vec2::new(piece.x, piece.y) + rotate(point, piece.angle))
                    .collect(),
            );
        }
    }
    result
}

fn piece_is_parallel_to_wall(piece: &HomePieceOfFurniture, wall: &Wall) -> bool {
    let delta = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start);
    if delta.length_squared() <= f32::EPSILON {
        return false;
    }
    let wall_angle = delta.y.atan2(delta.x);
    let difference = (wall_angle - piece.angle)
        .abs()
        .rem_euclid(std::f32::consts::PI);
    let margin = if wall.arc_extent.is_some() {
        10_f32.to_radians()
    } else {
        1_f32.to_radians()
    };
    difference <= margin || std::f32::consts::PI - difference <= margin
}

fn clip_polygon_to_rect(mut polygon: Vec<Vec2>, rectangle: LocalRect) -> Vec<Vec2> {
    let boundaries = [
        (0_u8, rectangle.x, true),
        (0, rectangle.x + rectangle.width, false),
        (1, rectangle.y, true),
        (1, rectangle.y + rectangle.height, false),
    ];
    for (axis, boundary, keep_greater) in boundaries {
        if polygon.is_empty() {
            break;
        }
        let input = std::mem::take(&mut polygon);
        let mut previous = *input.last().expect("nonempty clipped polygon");
        let mut previous_inside = coordinate(previous, axis, boundary, keep_greater);
        for current in input {
            let current_inside = coordinate(current, axis, boundary, keep_greater);
            if current_inside != previous_inside {
                let denominator = if axis == 0 {
                    current.x - previous.x
                } else {
                    current.y - previous.y
                };
                if denominator.abs() > f32::EPSILON {
                    let previous_coordinate = if axis == 0 { previous.x } else { previous.y };
                    let t = (boundary - previous_coordinate) / denominator;
                    polygon.push(previous + (current - previous) * t);
                }
            }
            if current_inside {
                polygon.push(current);
            }
            previous = current;
            previous_inside = current_inside;
        }
    }
    polygon
}

fn coordinate(point: Vec2, axis: u8, boundary: f32, keep_greater: bool) -> bool {
    let value = if axis == 0 { point.x } else { point.y };
    if keep_greater {
        value >= boundary
    } else {
        value <= boundary
    }
}

fn svg_horizontal_bounds(path: &str) -> Option<(f32, f32)> {
    let trimmed = path.trim_start();
    if !trimmed.starts_with(['M', 'm']) {
        return None;
    }
    let tokens = svg_tokens(trimmed);
    let mut index = 0;
    let mut command = 'M';
    let mut current = Vec2::ZERO;
    let mut minimum = f32::INFINITY;
    let mut maximum = f32::NEG_INFINITY;
    while index < tokens.len() {
        if let SvgToken::Command(value) = tokens[index] {
            command = value;
            index += 1;
            if matches!(command, 'Z' | 'z') {
                continue;
            }
        }
        let relative = command.is_ascii_lowercase();
        match command.to_ascii_uppercase() {
            'M' | 'L' => {
                let x = token_number(tokens.get(index))?;
                let y = token_number(tokens.get(index + 1))?;
                index += 2;
                current = if relative {
                    current + Vec2::new(x, y)
                } else {
                    Vec2::new(x, y)
                };
            }
            'H' => {
                let x = token_number(tokens.get(index))?;
                index += 1;
                current.x = if relative { current.x + x } else { x };
            }
            'V' => {
                let y = token_number(tokens.get(index))?;
                index += 1;
                current.y = if relative { current.y + y } else { y };
            }
            _ => return None,
        }
        minimum = minimum.min(current.x);
        maximum = maximum.max(current.x);
    }
    (minimum.is_finite() && maximum >= minimum).then_some((minimum, maximum - minimum))
}

#[derive(Clone, Copy)]
enum SvgToken {
    Command(char),
    Number(f32),
}

fn token_number(token: Option<&SvgToken>) -> Option<f32> {
    match token? {
        SvgToken::Number(value) => Some(*value),
        SvgToken::Command(_) => None,
    }
}

fn svg_tokens(path: &str) -> Vec<SvgToken> {
    let chars = path.char_indices().collect::<Vec<_>>();
    let mut result = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let (byte, character) = chars[index];
        if character.is_ascii_alphabetic() {
            result.push(SvgToken::Command(character));
            index += 1;
        } else if character.is_ascii_digit() || matches!(character, '-' | '+' | '.') {
            let start = byte;
            index += 1;
            while index < chars.len()
                && (chars[index].1.is_ascii_digit()
                    || matches!(chars[index].1, '.' | 'e' | 'E')
                    || matches!(chars[index].1, '-' | '+')
                        && matches!(chars[index - 1].1, 'e' | 'E'))
            {
                index += 1;
            }
            let end = chars.get(index).map_or(path.len(), |(byte, _)| *byte);
            if let Ok(value) = path[start..end].parse() {
                result.push(SvgToken::Number(value));
            }
        } else {
            index += 1;
        }
    }
    result
}

fn source(kind: PlanItemKind, id: &ObjectId) -> PrimitiveSource {
    PrimitiveSource {
        kind,
        id: id.clone(),
    }
}

fn grid_positions(min: f32, max: f32, step: f32) -> impl Iterator<Item = f32> {
    // Java's `(int)` cast truncates toward zero here rather than flooring.
    let start = (min / step).trunc() as i64;
    let end = (max / step).ceil() as i64;
    (start..end)
        .map(move |index| index as f32 * step)
        .filter(move |position| *position < max)
}

fn compass_point(compass: CompassDisplay, local: Vec2) -> Vec2 {
    let (sin, cos) = compass.north_direction_radians.sin_cos();
    compass.center_cm + Vec2::new(local.x * cos - local.y * sin, local.x * sin + local.y * cos)
}

fn rotate(point: Vec2, angle: f32) -> Vec2 {
    let (sin, cos) = angle.sin_cos();
    Vec2::new(point.x * cos - point.y * sin, point.x * sin + point.y * cos)
}

pub(crate) fn find_level<'a>(home: &'a Home, id: &ObjectId) -> Option<&'a Level> {
    home.levels.iter().find(|level| &level.id == id)
}

pub(crate) fn simple_item_is_viewable(
    home: &Home,
    item_id: Option<&ObjectId>,
    selected: Option<&Level>,
) -> bool {
    match item_id {
        None => true,
        Some(id) => match (find_level(home, id), selected) {
            (Some(item), Some(selected)) => {
                item.viewable
                    && (item.id == selected.id
                        || (item.elevation == selected.elevation
                            && item.elevation_index < selected.elevation_index))
            }
            _ => false,
        },
    }
}

fn room_paint_rank(room: &Room) -> u8 {
    match (room.floor_visible, room.ceiling_visible) {
        (false, false) => 0,
        (true, false) => 1,
        (true, true) => 2,
        (false, true) => 3,
    }
}

pub(crate) fn ground_elevation(home: &Home, piece: &HomePieceOfFurniture) -> f32 {
    piece.elevation
        + piece
            .level_id
            .as_ref()
            .and_then(|id| find_level(home, id))
            .map_or(0.0, |level| level.elevation)
}

pub(crate) fn furniture_is_viewable(
    home: &Home,
    piece: &HomePieceOfFurniture,
    selected: Option<&Level>,
) -> bool {
    if !piece.plan_visible() {
        return false;
    }
    let Some(id) = piece.level_id.as_ref() else {
        return true;
    };
    let (Some(item), Some(selected)) = (find_level(home, id), selected) else {
        return false;
    };
    item.viewable
        && (item.id == selected.id
            || (item.elevation == selected.elevation
                && item.elevation_index < selected.elevation_index)
            || (item.elevation < selected.elevation
                && (if piece.staircase_cut_out_shape.is_some() {
                    ground_elevation(home, piece) + piece.height_in_plan.unwrap_or(piece.height)
                        >= selected.elevation
                } else {
                    ground_elevation(home, piece) + piece.height_in_plan.unwrap_or(piece.height)
                        > selected.elevation
                })))
}

pub(crate) fn wall_is_viewable(home: &Home, wall: &Wall, selected: Option<&Level>) -> bool {
    let Some(id) = wall.level_id.as_ref() else {
        return true;
    };
    let (Some(item), Some(selected)) = (find_level(home, id), selected) else {
        return false;
    };
    item.viewable
        && (item.id == selected.id
            || (item.elevation == selected.elevation
                && item.elevation_index < selected.elevation_index)
            || (item.elevation < selected.elevation
                && item.elevation + wall.height.unwrap_or(home.wall_height) > selected.elevation))
}

pub(crate) fn label_is_viewable(home: &Home, label: &Label, selected: Option<&Level>) -> bool {
    let Some(id) = label.level_id.as_ref() else {
        return true;
    };
    let (Some(item), Some(selected)) = (find_level(home, id), selected) else {
        return false;
    };
    item.viewable
        && (item.id == selected.id
            || (item.elevation == selected.elevation
                && item.elevation_index < selected.elevation_index)
            || (item.elevation < selected.elevation
                && item.elevation + label.elevation > selected.elevation))
}

pub(crate) fn dimension_line_is_viewable(
    home: &Home,
    line: &DimensionLine,
    selected: Option<&Level>,
) -> bool {
    let Some(id) = line.level_id.as_ref() else {
        return true;
    };
    let (Some(item), Some(selected)) = (find_level(home, id), selected) else {
        return false;
    };
    item.viewable
        && (item.id == selected.id
            || (item.elevation == selected.elevation
                && item.elevation_index < selected.elevation_index)
            || (item.elevation < selected.elevation
                && item.elevation + line.elevation_start.max(line.elevation_end)
                    > selected.elevation))
}

pub(crate) fn furniture_points(piece: &HomePieceOfFurniture) -> [Vec2; 4] {
    let half_width = piece.width_in_plan.unwrap_or(piece.width) / 2.0;
    let half_depth = piece.depth_in_plan.unwrap_or(piece.depth) / 2.0;
    [
        Vec2::new(-half_width, -half_depth),
        Vec2::new(half_width, -half_depth),
        Vec2::new(half_width, half_depth),
        Vec2::new(-half_width, half_depth),
    ]
    .map(|point| Vec2::new(piece.x, piece.y) + rotate(point, piece.angle))
}

/// `java.awt.geom.Area` union of wall polygons, returned as its boundary
/// rings (outer and hole contours alike) without the closing duplicate point.
pub(crate) fn union_polygon_rings(polygons: Vec<Vec<Vec2>>) -> Vec<Vec<Vec2>> {
    use geo::{BooleanOps, LineString, MultiPolygon, Polygon};
    let mut area = MultiPolygon::<f64>::new(Vec::new());
    for points in polygons.into_iter().filter(|points| points.len() >= 3) {
        let ring = LineString::from(
            points
                .iter()
                .map(|point| (f64::from(point.x), f64::from(point.y)))
                .collect::<Vec<_>>(),
        );
        area = area.union(&MultiPolygon::new(vec![Polygon::new(ring, Vec::new())]));
    }
    let mut rings = Vec::new();
    for polygon in area.0 {
        for ring in std::iter::once(polygon.exterior()).chain(polygon.interiors()) {
            let points = ring
                .0
                .iter()
                .take(ring.0.len().saturating_sub(1))
                .map(|point| Vec2::new(point.x as f32, point.y as f32))
                .collect::<Vec<_>>();
            if points.len() >= 3 {
                rings.push(points);
            }
        }
    }
    rings
}

pub(crate) fn wall_polygon(home: &Home, wall: &Wall) -> Vec<Vec2> {
    let mut points = unjoined_wall_polygon(wall);
    if points.len() < 4 {
        return points;
    }
    let left_start = 0;
    let right_start = points.len() - 1;
    let left_end = points.len() / 2 - 1;
    let right_end = points.len() / 2;

    if let Some(joined) = wall
        .wall_at_start_id
        .as_ref()
        .and_then(|id| home.walls.iter().find(|candidate| &candidate.id == id))
    {
        let joined_points = unjoined_wall_polygon(joined);
        if joined_points.len() >= 4 {
            let joined_left_start = 0;
            let joined_right_start = joined_points.len() - 1;
            let joined_left_end = joined_points.len() / 2 - 1;
            let joined_right_end = joined_points.len() / 2;
            let joined_at_end = joined.wall_at_end_id.as_ref() == Some(&wall.id)
                && (joined.wall_at_start_id.as_ref() != Some(&wall.id)
                    || (joined.x_end == wall.x_start && joined.y_end == wall.y_start));
            let joined_at_start = joined.wall_at_start_id.as_ref() == Some(&wall.id)
                && (joined.wall_at_end_id.as_ref() != Some(&wall.id)
                    || (joined.x_start == wall.x_start && joined.y_start == wall.y_start));
            let limit = 2.0 * wall.thickness.max(joined.thickness);
            if joined_at_end {
                points[left_start] = limited_line_intersection(
                    points[left_start],
                    points[left_start + 1],
                    joined_points[joined_left_end],
                    joined_points[joined_left_end - 1],
                    limit,
                );
                points[right_start] = limited_line_intersection(
                    points[right_start],
                    points[right_start - 1],
                    joined_points[joined_right_end],
                    joined_points[joined_right_end + 1],
                    limit,
                );
            } else if joined_at_start {
                points[left_start] = limited_line_intersection(
                    points[left_start],
                    points[left_start + 1],
                    joined_points[joined_right_start],
                    joined_points[joined_right_start - 1],
                    limit,
                );
                points[right_start] = limited_line_intersection(
                    points[right_start],
                    points[right_start - 1],
                    joined_points[joined_left_start],
                    joined_points[joined_left_start + 1],
                    limit,
                );
            }
        }
    }

    if let Some(joined) = wall
        .wall_at_end_id
        .as_ref()
        .and_then(|id| home.walls.iter().find(|candidate| &candidate.id == id))
    {
        let joined_points = unjoined_wall_polygon(joined);
        if joined_points.len() >= 4 {
            let joined_left_start = 0;
            let joined_right_start = joined_points.len() - 1;
            let joined_left_end = joined_points.len() / 2 - 1;
            let joined_right_end = joined_points.len() / 2;
            let joined_at_start = joined.wall_at_start_id.as_ref() == Some(&wall.id)
                && (joined.wall_at_end_id.as_ref() != Some(&wall.id)
                    || (joined.x_start == wall.x_end && joined.y_start == wall.y_end));
            let joined_at_end = joined.wall_at_end_id.as_ref() == Some(&wall.id)
                && (joined.wall_at_start_id.as_ref() != Some(&wall.id)
                    || (joined.x_end == wall.x_end && joined.y_end == wall.y_end));
            let limit = 2.0 * wall.thickness.max(joined.thickness);
            if joined_at_start {
                points[left_end] = limited_line_intersection(
                    points[left_end],
                    points[left_end - 1],
                    joined_points[joined_left_start],
                    joined_points[joined_left_start + 1],
                    limit,
                );
                points[right_end] = limited_line_intersection(
                    points[right_end],
                    points[right_end + 1],
                    joined_points[joined_right_start],
                    joined_points[joined_right_start - 1],
                    limit,
                );
            } else if joined_at_end {
                points[left_end] = limited_line_intersection(
                    points[left_end],
                    points[left_end - 1],
                    joined_points[joined_right_end],
                    joined_points[joined_right_end + 1],
                    limit,
                );
                points[right_end] = limited_line_intersection(
                    points[right_end],
                    points[right_end + 1],
                    joined_points[joined_left_end],
                    joined_points[joined_left_end - 1],
                    limit,
                );
            }
        }
    }
    points
}

/// Mirrors `Wall.computeIntersection`, including its near-parallel and miter
/// length limits. Those thresholds are observable in legacy Java homes.
fn limited_line_intersection(
    point1: Vec2,
    point2: Vec2,
    point3: Vec2,
    point4: Vec2,
    limit: f32,
) -> Vec2 {
    let alpha1 = (point2.y - point1.y) / (point2.x - point1.x);
    let alpha2 = (point4.y - point3.y) / (point4.x - point3.x);
    if alpha1 == alpha2 {
        return point1;
    }
    let (mut x, mut y) = (point1.x, point1.y);
    if alpha1.abs() > 4_000.0 {
        if alpha2.abs() < 4_000.0 {
            x = point1.x;
            let beta2 = point4.y - alpha2 * point4.x;
            y = alpha2 * x + beta2;
        }
    } else if alpha2.abs() > 4_000.0 {
        if alpha1.abs() < 4_000.0 {
            x = point3.x;
            let beta1 = point2.y - alpha1 * point2.x;
            y = alpha1 * x + beta1;
        }
    } else {
        let same_signum = alpha1.signum() == alpha2.signum();
        let slope_ratio = if alpha1.abs() > alpha2.abs() {
            alpha1 / alpha2
        } else {
            alpha2 / alpha1
        };
        if (alpha1 - alpha2).abs() > 1.0e-5 && (!same_signum || slope_ratio > 1.004) {
            let beta1 = point2.y - alpha1 * point2.x;
            let beta2 = point4.y - alpha2 * point4.x;
            x = (beta2 - beta1) / (alpha1 - alpha2);
            y = alpha1 * x + beta1;
        }
    }
    let intersection = Vec2::new(x, y);
    if intersection.distance_squared(point1) < limit * limit {
        intersection
    } else {
        point1
    }
}

fn unjoined_wall_polygon(wall: &Wall) -> Vec<Vec2> {
    let delta = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start);
    if let Some(extent) = wall.arc_extent.filter(|extent| extent.abs() > f32::EPSILON)
        && delta.length_squared() > 1.0e-10
    {
        return round_wall_polygon(wall, extent);
    }
    let angle = delta.y.atan2(delta.x);
    let (sin, cos) = angle.sin_cos();
    let dx = sin * wall.thickness / 2.0;
    let dy = cos * wall.thickness / 2.0;
    vec![
        Vec2::new(wall.x_start + dx, wall.y_start - dy),
        Vec2::new(wall.x_end + dx, wall.y_end - dy),
        Vec2::new(wall.x_end - dx, wall.y_end + dy),
        Vec2::new(wall.x_start - dx, wall.y_start + dy),
    ]
}

fn polyline_cap(style: PolylineCapStyle) -> LineCap {
    match style {
        PolylineCapStyle::Butt => LineCap::Butt,
        PolylineCapStyle::Square => LineCap::Square,
        PolylineCapStyle::Round => LineCap::Round,
    }
}

fn polyline_join(style: PolylineJoinStyle) -> LineJoin {
    match style {
        PolylineJoinStyle::Bevel => LineJoin::Bevel,
        PolylineJoinStyle::Miter => LineJoin::Miter,
        PolylineJoinStyle::Round | PolylineJoinStyle::Curved => LineJoin::Round,
    }
}

fn polyline_dash_pattern(polyline: &Polyline) -> Vec<f32> {
    match polyline.dash_style {
        PolylineDashStyle::Solid => Vec::new(),
        PolylineDashStyle::Dot => vec![1.0, 1.0],
        PolylineDashStyle::Dash => vec![4.0, 2.0],
        PolylineDashStyle::DashDot => vec![8.0, 2.0, 2.0, 2.0],
        PolylineDashStyle::DashDotDot => vec![8.0, 2.0, 2.0, 2.0, 2.0, 2.0],
        PolylineDashStyle::Customized => polyline.dash_pattern.clone().unwrap_or_default(),
    }
}

/// Java retains cubic curves. Until the primitive vocabulary grows a Bezier
/// variant, sample the exact Java control points at fixed intervals.
pub(crate) fn polyline_points(polyline: &Polyline) -> Vec<Vec2> {
    if polyline.join_style != PolylineJoinStyle::Curved || polyline.points.len() < 2 {
        return polyline.points.clone();
    }
    const STEPS_PER_SEGMENT: usize = 16;
    let points = &polyline.points;
    let segment_count = if polyline.closed_path {
        points.len()
    } else {
        points.len() - 1
    };
    let mut sampled = Vec::with_capacity(segment_count * STEPS_PER_SEGMENT + 1);
    sampled.push(points[0]);
    for index in 0..segment_count {
        let previous = points[if index == 0 {
            points.len() - 1
        } else {
            index - 1
        }];
        let point = points[index];
        let next = points[if index == points.len() - 1 {
            0
        } else {
            index + 1
        }];
        let next_next = points[(index + 2) % points.len()];
        let control1 = point
            + if index != 0 || polyline.closed_path {
                (next - previous) / 3.625
            } else {
                Vec2::ZERO
            };
        let control2 = next
            + if index != points.len() - 2 || polyline.closed_path {
                (point - next_next) / 3.625
            } else {
                Vec2::ZERO
            };
        for step in 1..=STEPS_PER_SEGMENT {
            let t = step as f32 / STEPS_PER_SEGMENT as f32;
            let one_minus_t = 1.0 - t;
            sampled.push(
                point * one_minus_t.powi(3)
                    + control1 * (3.0 * one_minus_t.powi(2) * t)
                    + control2 * (3.0 * one_minus_t * t * t)
                    + next * t.powi(3),
            );
        }
    }
    sampled
}

fn round_wall_polygon(wall: &Wall, extent: f32) -> Vec<Vec2> {
    // Mirrors Wall.getArcCircleCenter and its symmetric point-generation path.
    let distance = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start).length();
    let center_angle = if extent.abs() > std::f32::consts::PI {
        -(std::f32::consts::PI + extent) / 2.0
    } else {
        (std::f32::consts::PI - extent) / 2.0
    };
    let center_distance = -(center_angle.tan() * distance / 2.0);
    let midpoint = Vec2::new(
        (wall.x_start + wall.x_end) / 2.0,
        (wall.y_start + wall.y_end) / 2.0,
    );
    let angle = (wall.x_start - wall.x_end).atan2(wall.y_end - wall.y_start);
    let center = midpoint + Vec2::new(angle.cos(), angle.sin()) * center_distance;
    let start_angle = (center.y - wall.y_start).atan2(center.x - wall.x_start)
        + 2.0 * (wall.y_start - wall.y_end).atan2(wall.x_end - wall.x_start);
    let radius = center.distance(Vec2::new(wall.x_start, wall.y_start));
    let outer_radius = radius + wall.thickness / 2.0;
    let inner_radius = (radius - wall.thickness / 2.0).max(0.0);
    let outer_length = outer_radius * extent.abs();
    if outer_length <= f32::EPSILON {
        return Vec::new();
    }
    let mut delta = extent / outer_length.sqrt();
    let mut steps = (extent / delta) as usize;
    if (extent - steps as f32 * delta).abs() > 1.0e-6 {
        steps += 1;
        delta = extent / steps as f32;
    }
    let mut first = Vec::with_capacity(steps + 1);
    let mut second = Vec::with_capacity(steps + 1);
    for index in 0..=steps {
        let angle = start_angle + extent - index as f32 * delta;
        let radial = Vec2::new(angle.cos(), -angle.sin());
        let inner = center + radial * inner_radius;
        let outer = center + radial * outer_radius;
        if delta > 0.0 {
            first.push(outer);
            second.push(inner);
        } else {
            first.push(inner);
            second.push(outer);
        }
    }
    second.reverse();
    first.extend(second);
    first
}

fn polygon_area(points: &[Vec2]) -> f32 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum::<f32>()
        .abs()
        / 2.0
}

fn polygon_bounds_center(points: &[Vec2]) -> Option<Vec2> {
    let first = *points.first()?;
    if !first.is_finite() {
        return None;
    }
    let mut min = first;
    let mut max = first;
    for point in &points[1..] {
        if !point.is_finite() {
            return None;
        }
        min = min.min(*point);
        max = max.max(*point);
    }
    Some((min + max) / 2.0)
}

#[derive(Default)]
struct CanonicalWriter {
    bytes: Vec<u8>,
}

impl CanonicalWriter {
    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }
    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }
    fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }
    fn string(&mut self, value: &str) {
        self.u32(value.len() as u32);
        self.bytes.extend_from_slice(value.as_bytes());
    }
    fn byte_slice(&mut self, value: &[u8]) {
        self.u32(value.len() as u32);
        self.bytes.extend_from_slice(value);
    }
    fn vec2(&mut self, value: Vec2) {
        self.f32(value.x);
        self.f32(value.y);
    }
    fn points(&mut self, points: &[Vec2]) {
        self.u32(points.len() as u32);
        for point in points {
            self.vec2(*point);
        }
    }
    fn background_image(&mut self, draw: &BackgroundImageDraw) {
        self.u8(draw.layer as u8);
        match &draw.image.owner {
            BackgroundImageOwner::Home => self.u8(0),
            BackgroundImageOwner::Level(id) => {
                self.u8(1);
                self.string(id.as_str());
            }
        }
        self.string(&draw.image.content_key);
        self.u32(draw.image.width_px);
        self.u32(draw.image.height_px);
        self.byte_slice(&draw.image.rgba8);
        self.f32(draw.image.pixel_scale_cm);
        self.vec2(draw.image.top_left_cm);
        self.vec2(draw.image.bounds_cm.min);
        self.vec2(draw.image.bounds_cm.max);
        self.f32(draw.image.opacity);
        self.u8(match draw.image.interpolation {
            ImageInterpolation::Nearest => 0,
            ImageInterpolation::Bilinear => 1,
        });
    }
    fn primitive(&mut self, primitive: &DrawPrimitive) {
        self.u8(primitive.layer as u8);
        match &primitive.source {
            Some(source) => {
                self.u8(1);
                self.u8(source.kind as u8);
                self.string(source.id.as_str());
            }
            None => self.u8(0),
        }
        self.style(&primitive.style);
        match &primitive.geometry {
            PrimitiveGeometry::Line { from_cm, to_cm } => {
                self.u8(0);
                self.vec2(*from_cm);
                self.vec2(*to_cm);
            }
            PrimitiveGeometry::Polyline { points_cm, closed } => {
                self.u8(1);
                self.points(points_cm);
                self.u8((*closed).into());
            }
            PrimitiveGeometry::Polygon { points_cm } => {
                self.u8(2);
                self.points(points_cm);
            }
            PrimitiveGeometry::Circle {
                center_cm,
                radius_cm,
            } => {
                self.u8(3);
                self.vec2(*center_cm);
                self.f32(*radius_cm);
            }
            PrimitiveGeometry::Text {
                position_cm,
                angle_radians,
                value,
            } => {
                self.u8(4);
                self.vec2(*position_cm);
                self.f32(*angle_radians);
                self.string(value);
            }
        }
    }
    fn style(&mut self, style: &DrawStyle) {
        self.u8(style.role as u8);
        match style.fill {
            Some(color) => {
                self.u8(1);
                self.u32(color.0);
            }
            None => self.u8(0),
        }
        match &style.raster_fill {
            Some(fill) => {
                self.u8(1);
                self.string(&fill.image.content_key);
                self.u32(fill.image.width_px);
                self.u32(fill.image.height_px);
                self.u32((fill.image.semantic_hash64 & 0xFFFF_FFFF) as u32);
                self.u32((fill.image.semantic_hash64 >> 32) as u32);
                self.vec2(fill.origin_cm);
                self.vec2(fill.x_axis_cm);
                self.vec2(fill.y_axis_cm);
                self.u8(fill.repeat as u8);
                self.f32(fill.opacity);
                self.u8(match fill.interpolation {
                    ImageInterpolation::Nearest => 0,
                    ImageInterpolation::Bilinear => 1,
                });
                match fill.tint {
                    Some(tint) => {
                        self.u8(1);
                        self.u32(tint.0);
                    }
                    None => self.u8(0),
                }
            }
            None => self.u8(0),
        }
        match &style.stroke {
            Some(stroke) => {
                self.u8(1);
                self.u32(stroke.color.0);
                self.f32(stroke.width_cm);
                self.u8(stroke.cap as u8);
                self.u8(stroke.join as u8);
                self.u32(stroke.dash_pattern_cm.len() as u32);
                for dash in &stroke.dash_pattern_cm {
                    self.f32(*dash);
                }
                self.f32(stroke.dash_offset_cm);
            }
            None => self.u8(0),
        }
        match &style.text {
            Some(text) => {
                self.u8(1);
                self.u32(text.color.0);
                self.f32(text.size_cm);
                self.u8(text.align as u8);
                self.u8(text.bold.into());
                self.u8(text.italic.into());
                match &text.font_name {
                    Some(font_name) => {
                        self.u8(1);
                        self.string(font_name);
                    }
                    None => self.u8(0),
                }
                match text.outline_color {
                    Some(color) => {
                        self.u8(1);
                        self.u32(color.0);
                    }
                    None => self.u8(0),
                }
                match text.pitch_radians {
                    Some(pitch) => {
                        self.u8(1);
                        self.f32(pitch);
                    }
                    None => self.u8(0),
                }
                self.f32(text.layout.metrics.ascent);
                self.f32(text.layout.metrics.descent);
                self.f32(text.layout.metrics.leading);
                self.points(&text.layout.bounds);
                self.f32(text.layout.outline_stroke_width);
                match text.layout.outline_font_size {
                    Some(size) => {
                        self.u8(1);
                        self.f32(size);
                    }
                    None => self.u8(0),
                }
                self.u32(text.layout.lines.len() as u32);
                for line in &text.layout.lines {
                    self.u32(line.line_index as u32);
                    self.string(&line.value);
                    self.f32(line.width);
                    self.vec2(line.baseline);
                }
            }
            None => self.u8(0),
        }
    }
}
