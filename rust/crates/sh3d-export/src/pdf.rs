//! PDF printing backend derived from `HomePDFPrinter` and
//! `HomePrintableComponent` in Sweet Home 3D r9047.
//!
//! The component order is furniture, plan, then 3D. Page dimensions and
//! margins are points, while plan geometry remains in model centimeters.

use std::{
    cmp::Ordering,
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use flate2::{Compression, write::ZlibEncoder};
use glam::Vec2;
use pdf_writer::{
    Content, Finish, Name, Pdf, Rect, Ref, Str, TextStr,
    types::{CidFontType, FontFlags, LineCapStyle, LineJoinStyle, SystemInfo, UnicodeCmap},
};
use sh3d_core::{Home, HomePieceOfFurniture, HomePrint, ObjectId, PaperOrientation};
use sh3d_render::{
    Color, DrawPrimitive, ImageInterpolation, LineCap, LineJoin, ModelRect, PlanDisplayList,
    PlanRasterFill, PrimitiveGeometry, RasterRepeat, StyleRole, TextAlign,
};
use skrifa::{
    FontRef, MetadataProvider,
    instance::{LocationRef, Size},
};
use thiserror::Error;

use crate::csv::{CsvColumn, CsvLengthFormat, furniture_field};

const POINTS_PER_CENTIMETER: f32 = 72.0 / 2.54;
const HEADER_FOOTER_FONT_SIZE: f32 = 11.0;
const HEADER_FOOTER_GAP: f32 = 0.2 * POINTS_PER_CENTIMETER;
const HEADER_FOOTER_ASCENT: f32 = 11.0;
const HEADER_FOOTER_DESCENT: f32 = 3.0;
const TABLE_FONT_SIZE: f32 = 8.0;
const TABLE_HEADER_FONT_SIZE: f32 = 9.0;
const TABLE_ROW_HEIGHT: f32 = 14.0;
const MAX_PDF_PAGES: usize = 512;
const MAX_RASTER_BYTES: usize = 256 * 1024 * 1024;

pub const PDF_COMPATIBILITY_GAPS: &[&str] = &[
    "base Helvetica remains the safe default; Java Windows font metrics require EmbeddedTrueType mode with tahoma.ttf",
    "exact iText object ordering isn't reproduced",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PdfFontMode {
    /// Portable PDF base font. Windows-1252 characters are retained.
    #[default]
    BaseHelvetica,
    /// Embed a TrueType font and use an Identity-H CID font with a ToUnicode map.
    EmbeddedTrueType(PathBuf),
}

/// A plan display and bounds for one Java printed level.
#[derive(Debug, Clone, Copy)]
pub struct PdfPlanLevel<'a> {
    pub level_id: Option<&'a ObjectId>,
    pub display: &'a PlanDisplayList,
    pub bounds_cm: ModelRect,
}

/// An already-rendered RGB image for the optional 3D print page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfRasterPage {
    pub width: u32,
    pub height: u32,
    pub rgb8: Vec<u8>,
}

impl PdfRasterPage {
    pub fn new(width: u32, height: u32, rgb8: Vec<u8>) -> Result<Self, PdfError> {
        let expected = usize::try_from(width)
            .ok()
            .and_then(|width| {
                usize::try_from(height)
                    .ok()
                    .and_then(|height| width.checked_mul(height))
            })
            .and_then(|pixels| pixels.checked_mul(3))
            .ok_or(PdfError::RasterTooLarge)?;
        if width == 0 || height == 0 || rgb8.len() != expected {
            return Err(PdfError::InvalidRaster);
        }
        if expected > MAX_RASTER_BYTES {
            return Err(PdfError::RasterTooLarge);
        }
        Ok(Self {
            width,
            height,
            rgb8,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfOptions {
    pub title: String,
    pub author: String,
    pub creator: String,
    /// Value used by the `$name` header/footer variable.
    pub home_presentation_name: String,
    /// Value used by the `$file` header/footer variable.
    pub home_file_name: String,
    /// Preformatted locale-specific value used by `$date`.
    pub date_text: String,
    /// Preformatted locale-specific value used by `$time`.
    pub time_text: String,
    /// PDF font policy. Embed `C:\Windows\Fonts\tahoma.ttf` for Java Windows parity.
    pub font_mode: PdfFontMode,
    /// Java table expansion state. Children are printed only for listed group IDs.
    pub expanded_furniture_group_ids: Vec<ObjectId>,
    pub furniture_length_format: CsvLengthFormat,
}

impl Default for PdfOptions {
    fn default() -> Self {
        Self {
            title: "Sweet Home 3D".into(),
            author: String::new(),
            creator: "Sweet Home 3D Rust".into(),
            home_presentation_name: "Untitled".into(),
            home_file_name: String::new(),
            date_text: String::new(),
            time_text: String::new(),
            font_mode: PdfFontMode::BaseHelvetica,
            expanded_furniture_group_ids: Vec::new(),
            furniture_length_format: CsvLengthFormat::Centimeters,
        }
    }
}

impl PdfOptions {
    pub fn java_windows_compatibility() -> Self {
        Self {
            creator: "Sweet Home 3D".into(),
            font_mode: PdfFontMode::EmbeddedTrueType(PathBuf::from(r"C:\Windows\Fonts\tahoma.ttf")),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfReport {
    pub bytes: Vec<u8>,
    pub page_count: usize,
    pub furniture_pages: usize,
    pub plan_pages: usize,
    pub view_3d_pages: usize,
    pub warnings: Vec<String>,
}

impl PdfReport {
    #[must_use]
    pub fn semantic_hash64(&self) -> u64 {
        self.bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }
}

#[derive(Debug, Error)]
pub enum PdfError {
    #[error("page dimensions or margins are invalid")]
    InvalidPageFormat,
    #[error("the plan bounds are invalid")]
    InvalidPlanBounds,
    #[error("the RGB raster dimensions or byte count are invalid")]
    InvalidRaster,
    #[error("the RGB raster exceeds the 256 MiB safety limit")]
    RasterTooLarge,
    #[error("the print settings select no printable pages")]
    NoPages,
    #[error("the selected print page range is outside the document")]
    InvalidPageSelection,
    #[error("the print job exceeds the {MAX_PDF_PAGES}-page safety limit")]
    TooManyPages,
    #[error("could not read or parse embedded TrueType font {path}: {reason}")]
    InvalidFont { path: PathBuf, reason: String },
    #[error("could not write PDF: {0}")]
    Io(#[from] std::io::Error),
}

/// Export the configured furniture table, plan, and optional 3D raster in the
/// same component order as Java's `HomePrintableComponent`.
pub fn export_home_pdf(
    home: &Home,
    plan: &PlanDisplayList,
    plan_bounds_cm: ModelRect,
    view_3d: Option<&PdfRasterPage>,
    options: &PdfOptions,
) -> Result<PdfReport, PdfError> {
    export_home_pdf_pages(home, plan, plan_bounds_cm, view_3d, options, None)
}

/// Exports an ordered subset of zero-based pages. Repeated indices implement
/// native printer copies and collation without relying on driver behavior.
pub fn export_home_pdf_pages(
    home: &Home,
    plan: &PlanDisplayList,
    plan_bounds_cm: ModelRect,
    view_3d: Option<&PdfRasterPage>,
    options: &PdfOptions,
    selected_pages: Option<&[usize]>,
) -> Result<PdfReport, PdfError> {
    validate_bounds(plan_bounds_cm)?;
    let print = home.print.clone().unwrap_or_else(default_print);
    let level_ids = printed_plan_level_ids(home, &print);
    let levels = if level_ids.is_empty() {
        vec![PdfPlanLevel {
            level_id: home.selected_level_id.as_ref(),
            display: plan,
            bounds_cm: plan_bounds_cm,
        }]
    } else {
        level_ids
            .iter()
            .map(|level_id| PdfPlanLevel {
                level_id: Some(*level_id),
                display: plan,
                bounds_cm: plan_bounds_cm,
            })
            .collect()
    };
    let mut report =
        export_home_pdf_plan_levels_pages(home, &levels, view_3d, options, selected_pages)?;
    if levels.len() > 1 {
        report.warnings.push(
            "multiple printed levels use the same supplied display; use export_home_pdf_plan_levels for distinct level geometry"
                .into(),
        );
    }
    Ok(report)
}

pub fn export_home_pdf_plan_levels(
    home: &Home,
    plan_levels: &[PdfPlanLevel<'_>],
    view_3d: Option<&PdfRasterPage>,
    options: &PdfOptions,
) -> Result<PdfReport, PdfError> {
    export_home_pdf_plan_levels_pages(home, plan_levels, view_3d, options, None)
}

pub fn export_home_pdf_plan_levels_pages(
    home: &Home,
    plan_levels: &[PdfPlanLevel<'_>],
    view_3d: Option<&PdfRasterPage>,
    options: &PdfOptions,
    selected_pages: Option<&[usize]>,
) -> Result<PdfReport, PdfError> {
    for level in plan_levels {
        validate_bounds(level.bounds_cm)?;
    }
    let print = home.print.clone().unwrap_or_else(default_print);
    let format = PageFormat::from_print(&print)?;
    let furniture = printable_furniture(home, &print, options);
    let columns = furniture_columns(home);
    let mut warnings = Vec::new();
    let mut pages = Vec::new();

    if print.furniture_printed {
        let rows_per_page = format.rows_per_page(&print);
        if furniture.is_empty() {
            pages.push(PageKind::Furniture(Vec::new()));
        } else {
            pages.extend(
                furniture
                    .chunks(rows_per_page)
                    .map(|chunk| PageKind::Furniture(chunk.to_vec())),
            );
        }
    }
    if print.plan_printed {
        for (level_index, level) in plan_levels.iter().enumerate() {
            let (tile_columns, rows) =
                plan_tile_count(&print, level.bounds_cm, format.content_rect(&print));
            for row in 0..rows {
                for column in 0..tile_columns {
                    pages.push(PageKind::Plan {
                        level_index,
                        tile: PlanTile {
                            column,
                            row,
                            columns: tile_columns,
                            rows,
                        },
                    });
                }
            }
        }
        if plan_levels.is_empty() {
            warnings.push("plan printing was requested but no level display was supplied".into());
        }
    }
    if print.view_3d_printed {
        if let Some(raster) = view_3d {
            validate_raster(raster)?;
            pages.push(PageKind::View3d(raster));
        } else {
            warnings.push("3D printing was requested but no rendered 3D page was supplied".into());
        }
    }
    if pages.is_empty() {
        return Err(PdfError::NoPages);
    }
    if let Some(selected_pages) = selected_pages {
        if selected_pages.is_empty() {
            return Err(PdfError::NoPages);
        }
        if selected_pages.iter().any(|page| *page >= pages.len()) {
            return Err(PdfError::InvalidPageSelection);
        }
        pages = selected_pages
            .iter()
            .map(|page| pages[*page].clone())
            .collect();
    }
    if pages.len() > MAX_PDF_PAGES {
        return Err(PdfError::TooManyPages);
    }

    for level in plan_levels {
        if let Some(background) = level.display.background_image()
            && background.image.rgba8.len() > MAX_RASTER_BYTES
        {
            return Err(PdfError::RasterTooLarge);
        }
        for primitive in level.display.primitives() {
            if primitive
                .style
                .raster_fill
                .as_ref()
                .is_some_and(|fill| fill.image.rgba8.len() > MAX_RASTER_BYTES)
            {
                return Err(PdfError::RasterTooLarge);
            }
        }
        if level.display.primitives().iter().any(|primitive| {
            primitive
                .style
                .text
                .as_ref()
                .is_some_and(|text| text.bold || text.italic)
        }) {
            warnings.push("bold and italic plan text use the selected regular PDF font".into());
        }
        if level
            .display
            .primitives()
            .iter()
            .any(primitive_has_vector_alpha)
        {
            warnings
                .push("vector fill, stroke, or text alpha is flattened to opaque colors".into());
        }
    }

    let page_count = pages.len();
    let furniture_pages = pages
        .iter()
        .filter(|page| matches!(page, PageKind::Furniture(_)))
        .count();
    let plan_pages = pages
        .iter()
        .filter(|page| matches!(page, PageKind::Plan { .. }))
        .count();
    let view_3d_pages = pages
        .iter()
        .filter(|page| matches!(page, PageKind::View3d(_)))
        .count();
    let font = PdfFont::load(&options.font_mode)?;
    let bytes = write_pdf(
        home,
        plan_levels,
        &print,
        format,
        &pages,
        &columns,
        options,
        &font,
    );
    Ok(PdfReport {
        bytes,
        page_count,
        furniture_pages,
        plan_pages,
        view_3d_pages,
        warnings,
    })
}

/// Atomically replace `path` with a complete PDF generated in memory.
pub fn write_home_pdf(path: &Path, report: &PdfReport) -> Result<(), PdfError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("home.pdf");
    let temporary = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&temporary, &report.bytes)?;
    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(_error) if path.exists() => {
            fs::remove_file(path)?;
            fs::rename(&temporary, path).map_err(PdfError::Io)
        }
        Err(error) => Err(PdfError::Io(error)),
    }
}

#[derive(Debug, Clone, Copy)]
struct PageFormat {
    width: f32,
    height: f32,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

impl PageFormat {
    fn from_print(print: &HomePrint) -> Result<Self, PdfError> {
        if print
            .plan_scale
            .is_some_and(|scale| !scale.is_finite() || scale <= 0.0)
        {
            return Err(PdfError::InvalidPageFormat);
        }
        let (width, height, left, right, top, bottom) = match print.paper_orientation {
            PaperOrientation::Portrait => (
                print.paper_width,
                print.paper_height,
                print.paper_left_margin,
                print.paper_right_margin,
                print.paper_top_margin,
                print.paper_bottom_margin,
            ),
            PaperOrientation::Landscape => (
                print.paper_height,
                print.paper_width,
                print.paper_bottom_margin,
                print.paper_top_margin,
                print.paper_right_margin,
                print.paper_left_margin,
            ),
            PaperOrientation::ReverseLandscape => (
                print.paper_height,
                print.paper_width,
                print.paper_top_margin,
                print.paper_bottom_margin,
                print.paper_right_margin,
                print.paper_left_margin,
            ),
        };
        if ![width, height, left, right, top, bottom]
            .into_iter()
            .all(|value| value.is_finite() && value >= 0.0)
            || width <= left + right
            || height <= top + bottom
        {
            return Err(PdfError::InvalidPageFormat);
        }
        Ok(Self {
            width,
            height,
            left,
            right,
            top,
            bottom,
        })
    }

    fn content_rect(self, print: &HomePrint) -> Rect {
        let header = print
            .header_format
            .as_ref()
            .filter(|format| !format.trim().is_empty())
            .map_or(0.0, |_| {
                HEADER_FOOTER_ASCENT + HEADER_FOOTER_DESCENT + HEADER_FOOTER_GAP
            });
        let footer = print
            .footer_format
            .as_ref()
            .filter(|format| !format.trim().is_empty())
            .map_or(0.0, |_| {
                HEADER_FOOTER_ASCENT + HEADER_FOOTER_DESCENT + HEADER_FOOTER_GAP
            });
        Rect::new(
            self.left,
            self.bottom + footer,
            self.width - self.right,
            self.height - self.top - header,
        )
    }

    fn rows_per_page(self, print: &HomePrint) -> usize {
        let rect = self.content_rect(print);
        (((rect.y2 - rect.y1) - TABLE_ROW_HEIGHT * 2.0) / TABLE_ROW_HEIGHT)
            .floor()
            .max(1.0) as usize
    }
}

fn default_print() -> HomePrint {
    HomePrint {
        paper_orientation: PaperOrientation::Portrait,
        paper_width: 612.0,
        paper_height: 792.0,
        paper_top_margin: 36.0,
        paper_left_margin: 36.0,
        paper_bottom_margin: 36.0,
        paper_right_margin: 36.0,
        furniture_printed: true,
        plan_printed: true,
        printed_level_ids: None,
        view_3d_printed: true,
        plan_scale: None,
        header_format: None,
        footer_format: None,
    }
}

#[derive(Clone)]
enum PageKind<'a> {
    Furniture(Vec<&'a HomePieceOfFurniture>),
    Plan { level_index: usize, tile: PlanTile },
    View3d(&'a PdfRasterPage),
}

#[derive(Debug, Clone, Copy)]
struct PlanTile {
    column: usize,
    row: usize,
    columns: usize,
    rows: usize,
}

#[derive(Debug, Clone, Copy)]
struct ImageRefs {
    image: Ref,
    mask: Option<Ref>,
}

struct PageRefs {
    page: Ref,
    content: Ref,
    primary_image: Option<ImageRefs>,
    raster_fills: Vec<(usize, ImageRefs)>,
}

pub(crate) enum PdfFont {
    BaseHelvetica,
    Embedded(EmbeddedFont),
}

pub(crate) struct EmbeddedFont {
    bytes: Vec<u8>,
    glyphs: BTreeMap<char, u16>,
    unicode: BTreeMap<u16, char>,
    widths: BTreeMap<u16, f32>,
    bbox: Rect,
    ascent: f32,
    descent: f32,
    leading: f32,
    cap_height: f32,
    italic_angle: f32,
    fixed_pitch: bool,
}

impl PdfFont {
    pub(crate) fn load(mode: &PdfFontMode) -> Result<Self, PdfError> {
        let PdfFontMode::EmbeddedTrueType(path) = mode else {
            return Ok(Self::BaseHelvetica);
        };
        let bytes = fs::read(path).map_err(|error| PdfError::InvalidFont {
            path: path.clone(),
            reason: error.to_string(),
        })?;
        let font = FontRef::new(&bytes).map_err(|error| PdfError::InvalidFont {
            path: path.clone(),
            reason: format!("{error:?}"),
        })?;
        let metrics = font.metrics(Size::unscaled(), LocationRef::default());
        if metrics.units_per_em == 0 {
            return Err(PdfError::InvalidFont {
                path: path.clone(),
                reason: "font units-per-em is zero".into(),
            });
        }
        let scale = 1000.0 / f32::from(metrics.units_per_em);
        let glyph_metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
        let charmap = font.charmap();
        let mut glyphs = BTreeMap::new();
        let mut unicode = BTreeMap::new();
        let mut widths = BTreeMap::new();
        for codepoint in 0..=0x10_FFFF {
            let Some(character) = char::from_u32(codepoint) else {
                continue;
            };
            let Some(glyph) = charmap.map(character) else {
                continue;
            };
            let Ok(glyph_id) = u16::try_from(glyph.to_u32()) else {
                continue;
            };
            glyphs.insert(character, glyph_id);
            unicode.entry(glyph_id).or_insert(character);
            widths
                .entry(glyph_id)
                .or_insert_with(|| glyph_metrics.advance_width(glyph).unwrap_or_default() * scale);
        }
        let bounds = metrics.bounds.unwrap_or_default();
        Ok(Self::Embedded(EmbeddedFont {
            bytes,
            glyphs,
            unicode,
            widths,
            bbox: Rect::new(
                bounds.x_min * scale,
                bounds.y_min * scale,
                bounds.x_max * scale,
                bounds.y_max * scale,
            ),
            ascent: metrics.ascent * scale,
            descent: metrics.descent * scale,
            leading: metrics.leading * scale,
            cap_height: metrics.cap_height.unwrap_or(metrics.ascent) * scale,
            italic_angle: metrics.italic_angle,
            fixed_pitch: metrics.is_monospace,
        }))
    }

    pub(crate) fn object_count(&self) -> i32 {
        if matches!(self, Self::Embedded(_)) {
            5
        } else {
            1
        }
    }

    pub(crate) fn encode(&self, text: &str) -> Vec<u8> {
        match self {
            Self::BaseHelvetica => {
                let mut bytes = Vec::with_capacity(text.len());
                for character in text.chars() {
                    // WinAnsi has ¼ ½ ¾ but no eighths; spell those out
                    // instead of printing `?` in imperial dimensions.
                    let eighth: &[u8] = match character {
                        '⅛' => b"1/8",
                        '⅜' => b"3/8",
                        '⅝' => b"5/8",
                        '⅞' => b"7/8",
                        character => {
                            bytes.push(cp1252_byte(character));
                            continue;
                        }
                    };
                    if bytes.last().is_some_and(u8::is_ascii_digit) {
                        bytes.push(b' ');
                    }
                    bytes.extend_from_slice(eighth);
                }
                bytes
            }
            Self::Embedded(font) => {
                let fallback = font.glyphs.get(&'?').copied().unwrap_or_default();
                text.chars()
                    .flat_map(|character| {
                        font.glyphs
                            .get(&character)
                            .copied()
                            .unwrap_or(fallback)
                            .to_be_bytes()
                    })
                    .collect()
            }
        }
    }

    pub(crate) fn text_width(&self, text: &str, size: f32) -> f32 {
        match self {
            Self::BaseHelvetica => self.encode(text).len() as f32 * size * 0.5,
            Self::Embedded(font) => {
                let fallback = font.glyphs.get(&'?').copied().unwrap_or_default();
                text.chars()
                    .map(|character| {
                        let glyph = font.glyphs.get(&character).copied().unwrap_or(fallback);
                        font.widths.get(&glyph).copied().unwrap_or(500.0)
                    })
                    .sum::<f32>()
                    * size
                    / 1000.0
            }
        }
    }

    pub(crate) fn write(&self, pdf: &mut Pdf, font_id: Ref) {
        match self {
            Self::BaseHelvetica => {
                let mut font = pdf.type1_font(font_id);
                font.base_font(Name(b"Helvetica"));
                font.encoding_predefined(Name(b"WinAnsiEncoding"));
            }
            Self::Embedded(font) => {
                let cid_id = Ref::new(font_id.get() + 1);
                let descriptor_id = Ref::new(font_id.get() + 2);
                let file_id = Ref::new(font_id.get() + 3);
                let cmap_id = Ref::new(font_id.get() + 4);
                let system_info = SystemInfo {
                    registry: Str(b"Adobe"),
                    ordering: Str(b"Identity"),
                    supplement: 0,
                };
                pdf.type0_font(font_id)
                    .base_font(Name(b"SH3DTahoma"))
                    .encoding_predefined(Name(b"Identity-H"))
                    .descendant_font(cid_id)
                    .to_unicode(cmap_id);
                {
                    let mut cid = pdf.cid_font(cid_id);
                    cid.subtype(CidFontType::Type2)
                        .base_font(Name(b"SH3DTahoma"))
                        .system_info(system_info)
                        .font_descriptor(descriptor_id)
                        .default_width(500.0)
                        .cid_to_gid_map_predefined(Name(b"Identity"));
                    let mut widths = cid.widths();
                    for (&glyph, &width) in &font.widths {
                        widths.same(glyph, glyph, width);
                    }
                    drop(widths);
                    drop(cid);
                }
                let mut flags = FontFlags::SYMBOLIC;
                if font.fixed_pitch {
                    flags |= FontFlags::FIXED_PITCH;
                }
                pdf.font_descriptor(descriptor_id)
                    .name(Name(b"SH3DTahoma"))
                    .flags(flags)
                    .bbox(font.bbox)
                    .italic_angle(font.italic_angle)
                    .ascent(font.ascent)
                    .descent(font.descent)
                    .leading(font.leading)
                    .cap_height(font.cap_height)
                    .stem_v(80.0)
                    .font_file2(file_id);
                pdf.stream(file_id, &font.bytes)
                    .pair(Name(b"Length1"), font.bytes.len() as i32);
                let mut cmap = UnicodeCmap::<u16>::new(Name(b"SH3DUnicode"), system_info);
                for (&glyph, &character) in &font.unicode {
                    cmap.pair(glyph, character);
                }
                let cmap = cmap.finish();
                pdf.cmap(cmap_id, cmap.as_slice())
                    .name(Name(b"SH3DUnicode"))
                    .system_info(system_info);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_pdf(
    home: &Home,
    plan_levels: &[PdfPlanLevel<'_>],
    print: &HomePrint,
    format: PageFormat,
    pages: &[PageKind<'_>],
    columns: &[CsvColumn],
    options: &PdfOptions,
    font: &PdfFont,
) -> Vec<u8> {
    let catalog_id = Ref::new(1);
    let pages_id = Ref::new(2);
    let font_id = Ref::new(3);
    let info_id = Ref::new(3 + font.object_count());
    let mut next_ref = info_id.get() + 1;
    let mut page_refs = Vec::with_capacity(pages.len());
    for page in pages {
        let page_id = Ref::new(next_ref);
        next_ref += 1;
        let content_id = Ref::new(next_ref);
        next_ref += 1;
        let primary_image = match page {
            PageKind::View3d(_) => Some(allocate_image_refs(&mut next_ref, false)),
            PageKind::Plan { level_index, .. } => plan_levels[*level_index]
                .display
                .background_image()
                .map(|background| {
                    allocate_image_refs(
                        &mut next_ref,
                        rgba_needs_mask(&background.image.rgba8, background.image.opacity),
                    )
                }),
            PageKind::Furniture(_) => None,
        };
        let raster_fills = match page {
            PageKind::Plan { level_index, .. } => plan_levels[*level_index]
                .display
                .primitives()
                .iter()
                .enumerate()
                .filter_map(|(index, primitive)| {
                    primitive.style.raster_fill.as_ref().map(|fill| {
                        (
                            index,
                            allocate_image_refs(
                                &mut next_ref,
                                rgba_needs_mask(&fill.image.rgba8, fill.opacity),
                            ),
                        )
                    })
                })
                .collect(),
            _ => Vec::new(),
        };
        page_refs.push(PageRefs {
            page: page_id,
            content: content_id,
            primary_image,
            raster_fills,
        });
    }

    let mut pdf = Pdf::new();
    pdf.catalog(catalog_id).pages(pages_id);
    pdf.pages(pages_id)
        .kids(page_refs.iter().map(|refs| refs.page))
        .count(i32::try_from(pages.len()).unwrap_or(i32::MAX));
    font.write(&mut pdf, font_id);
    pdf.document_info(info_id)
        .title(TextStr(&options.title))
        .author(TextStr(&options.author))
        .creator(TextStr(&options.creator))
        .producer(TextStr("pdf-writer / Sweet Home 3D Rust"));
    for (index, (kind, refs)) in pages.iter().zip(page_refs.iter()).enumerate() {
        let mut content = Content::new();
        let content_rect = format.content_rect(print);
        match kind {
            PageKind::Furniture(rows) => draw_furniture(
                &mut content,
                home,
                rows,
                columns,
                options.furniture_length_format,
                content_rect,
                font,
            ),
            PageKind::Plan { level_index, tile } => {
                let level = &plan_levels[*level_index];
                let raster_names = refs
                    .raster_fills
                    .iter()
                    .enumerate()
                    .map(|(resource_index, (primitive_index, _))| {
                        (
                            *primitive_index,
                            format!("Rf{}", resource_index + 1).into_bytes(),
                        )
                    })
                    .collect::<Vec<_>>();
                draw_plan(
                    &mut content,
                    level.display,
                    level.bounds_cm,
                    print,
                    content_rect,
                    *tile,
                    refs.primary_image.map(|_| Name(b"Bg1")),
                    &raster_names,
                    font,
                );
            }
            PageKind::View3d(image) => draw_image(&mut content, image, content_rect),
        }
        let page_level_name = match kind {
            PageKind::Furniture(_) => common_printed_level_name(home, print),
            PageKind::Plan { level_index, .. }
                if print.plan_scale.is_none() || plan_levels.len() == 1 =>
            {
                level_name(home, plan_levels[*level_index].level_id)
            }
            PageKind::Plan { .. } => "",
            PageKind::View3d(_) => level_name(home, home.selected_level_id.as_ref()),
        };
        let scale_bounds = match kind {
            PageKind::Plan { level_index, .. } => plan_levels[*level_index].bounds_cm,
            _ => plan_levels
                .first()
                .map_or(ModelRect::new(Vec2::ZERO, Vec2::ONE), |level| {
                    level.bounds_cm
                }),
        };
        let plan_scale_text = format!(
            "1/{:.0}",
            1.0 / effective_plan_scale(print, scale_bounds, format.content_rect(print))
        );
        draw_header_footer(
            &mut content,
            print,
            format,
            options,
            &plan_scale_text,
            index + 1,
            pages.len(),
            page_level_name,
            font,
        );
        let bytes = content.finish();
        pdf.stream(refs.content, &bytes);

        let mut page = pdf.page(refs.page);
        page.media_box(Rect::new(0.0, 0.0, format.width, format.height))
            .parent(pages_id)
            .contents(refs.content);
        let mut resources = page.resources();
        resources.fonts().pair(Name(b"F1"), font_id);
        if refs.primary_image.is_some() || !refs.raster_fills.is_empty() {
            // One /XObject dictionary per page: repeating the key would leave
            // readers with only the last image, dropping floors and icons.
            let mut x_objects = resources.x_objects();
            if let Some(image) = refs.primary_image {
                let name = if matches!(kind, PageKind::Plan { .. }) {
                    Name(b"Bg1")
                } else {
                    Name(b"Im1")
                };
                x_objects.pair(name, image.image);
            }
            for (index, (_, image)) in refs.raster_fills.iter().enumerate() {
                let name = format!("Rf{}", index + 1);
                x_objects.pair(Name(name.as_bytes()), image.image);
            }
            x_objects.finish();
        }
        resources.finish();
        page.finish();

        if let Some(image_refs) = refs.primary_image {
            match kind {
                PageKind::View3d(image) => {
                    write_rgb_xobject(
                        &mut pdf,
                        image_refs.image,
                        image.width,
                        image.height,
                        &image.rgb8,
                    );
                }
                PageKind::Plan { level_index, .. } => {
                    if let Some(background) = plan_levels[*level_index].display.background_image() {
                        write_rgba_xobject(
                            &mut pdf,
                            image_refs,
                            background.image.width_px,
                            background.image.height_px,
                            &background.image.rgba8,
                            background.image.opacity,
                            background.image.interpolation,
                        );
                    }
                }
                PageKind::Furniture(_) => {}
            }
        }
        if let PageKind::Plan { level_index, .. } = kind {
            let plan = plan_levels[*level_index].display;
            for &(primitive_index, image_refs) in &refs.raster_fills {
                let fill = plan.primitives()[primitive_index]
                    .style
                    .raster_fill
                    .as_ref()
                    .expect("resource created from fill");
                write_rgba_xobject(
                    &mut pdf,
                    image_refs,
                    fill.image.width_px,
                    fill.image.height_px,
                    &fill.tinted_rgba8(),
                    fill.opacity,
                    fill.interpolation,
                );
            }
        }
    }
    pdf.finish()
}

#[allow(clippy::too_many_arguments)]
fn draw_furniture(
    content: &mut Content,
    home: &Home,
    rows: &[&HomePieceOfFurniture],
    table_columns: &[CsvColumn],
    length_format: CsvLengthFormat,
    rect: Rect,
    font: &PdfFont,
) {
    let width = rect.x2 - rect.x1;
    let weights = table_columns
        .iter()
        .map(|column| {
            rows.iter()
                .map(|piece| {
                    furniture_field(home, piece, column, length_format)
                        .chars()
                        .count()
                })
                .chain([column
                    .english_header_with_unit(length_format)
                    .chars()
                    .count()])
                .max()
                .unwrap_or(1)
                .clamp(4, 28) as f32
        })
        .collect::<Vec<_>>();
    let total_weight = weights.iter().sum::<f32>().max(1.0);
    let mut columns = Vec::with_capacity(table_columns.len() + 1);
    columns.push(rect.x1);
    for weight in weights {
        columns.push(columns.last().copied().unwrap_or(rect.x1) + width * weight / total_weight);
    }
    if let Some(last) = columns.last_mut() {
        *last = rect.x2;
    }
    let mut y = rect.y2 - TABLE_ROW_HEIGHT;
    content.set_stroke_rgb(0.72, 0.72, 0.72).set_line_width(0.5);
    let headers = table_columns
        .iter()
        .map(|column| column.english_header_with_unit(length_format))
        .collect::<Vec<_>>();
    draw_table_row(content, y, &columns, &headers, TABLE_HEADER_FONT_SIZE, font);
    y -= TABLE_ROW_HEIGHT;
    for piece in rows {
        let values = table_columns
            .iter()
            .map(|column| furniture_field(home, piece, column, length_format))
            .collect::<Vec<_>>();
        draw_table_row(content, y, &columns, &values, TABLE_FONT_SIZE, font);
        y -= TABLE_ROW_HEIGHT;
    }
    let bottom = (y + TABLE_ROW_HEIGHT).max(rect.y1);
    for &x in &columns {
        content.move_to(x, bottom).line_to(x, rect.y2).stroke();
    }
    let mut line_y = rect.y2;
    while line_y >= bottom {
        content
            .move_to(rect.x1, line_y)
            .line_to(rect.x2, line_y)
            .stroke();
        line_y -= TABLE_ROW_HEIGHT;
    }
    content
        .move_to(rect.x1, bottom)
        .line_to(rect.x2, bottom)
        .stroke();
}

fn draw_table_row(
    content: &mut Content,
    y: f32,
    columns: &[f32],
    values: &[String],
    size: f32,
    font: &PdfFont,
) {
    for (index, value) in values.iter().enumerate() {
        draw_text(
            content,
            columns[index] + 3.0,
            y + 3.5,
            size,
            value,
            [0.0, 0.0, 0.0],
            TextAlign::Left,
            columns[index + 1] - columns[index] - 6.0,
            font,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_plan(
    content: &mut Content,
    plan: &PlanDisplayList,
    bounds: ModelRect,
    print: &HomePrint,
    rect: Rect,
    tile: PlanTile,
    background_resource: Option<Name<'static>>,
    raster_names: &[(usize, Vec<u8>)],
    font: &PdfFont,
) {
    let model_width = (bounds.max.x - bounds.min.x).max(0.01);
    let model_height = (bounds.max.y - bounds.min.y).max(0.01);
    let scale = effective_plan_scale(print, bounds, rect) * POINTS_PER_CENTIMETER;
    let page_width = rect.x2 - rect.x1;
    let page_height = rect.y2 - rect.y1;
    let center_x = (page_width * tile.columns as f32 - model_width * scale).max(0.0) / 2.0;
    let center_y = (page_height * tile.rows as f32 - model_height * scale).max(0.0) / 2.0;
    let offset_x = rect.x1 - tile.column as f32 * page_width + center_x;
    let offset_y = rect.y1 - (tile.rows - 1 - tile.row) as f32 * page_height + center_y;
    content
        .save_state()
        .rect(rect.x1, rect.y1, page_width, page_height)
        .clip_nonzero()
        .end_path();
    if let (Some(background), Some(resource)) = (plan.background_image(), background_resource) {
        let top_left = Vec2::new(
            offset_x + (background.image.top_left_cm.x - bounds.min.x) * scale,
            offset_y + (bounds.max.y - background.image.top_left_cm.y) * scale,
        );
        let width = background.image.width_px as f32 * background.image.pixel_scale_cm * scale;
        let height = background.image.height_px as f32 * background.image.pixel_scale_cm * scale;
        content
            .save_state()
            .transform([width, 0.0, 0.0, height, top_left.x, top_left.y - height])
            .x_object(resource)
            .restore_state();
    }
    for (primitive_index, primitive) in plan.primitives().iter().enumerate() {
        if printable_style_role(primitive.style.role) {
            let raster_resource = raster_names
                .iter()
                .find(|(index, _)| *index == primitive_index)
                .map(|(_, name)| Name(name));
            draw_primitive(
                content,
                primitive,
                bounds,
                scale,
                Vec2::new(offset_x, offset_y),
                raster_resource,
                font,
            );
        }
    }
    content.restore_state();
}

fn write_rgb_xobject(pdf: &mut Pdf, id: Ref, width: u32, height: u32, rgb8: &[u8]) {
    let compressed = flate_pdf_stream(rgb8);
    let mut xobject = pdf.image_xobject(id, &compressed);
    xobject
        .width(i32::try_from(width).unwrap_or(i32::MAX))
        .height(i32::try_from(height).unwrap_or(i32::MAX))
        .bits_per_component(8);
    xobject.pair(Name(b"Filter"), Name(b"FlateDecode"));
    xobject.color_space().device_rgb();
}

pub(crate) fn flate_pdf_stream(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(bytes)
        .expect("writing into an in-memory zlib stream cannot fail");
    encoder
        .finish()
        .expect("finishing an in-memory zlib stream cannot fail")
}

fn allocate_image_refs(next_ref: &mut i32, mask: bool) -> ImageRefs {
    let image = Ref::new(*next_ref);
    *next_ref += 1;
    let mask = mask.then(|| {
        let id = Ref::new(*next_ref);
        *next_ref += 1;
        id
    });
    ImageRefs { image, mask }
}

fn rgba_needs_mask(rgba8: &[u8], opacity: f32) -> bool {
    opacity < 1.0 || rgba8.chunks_exact(4).any(|pixel| pixel[3] != 255)
}

fn write_rgba_xobject(
    pdf: &mut Pdf,
    refs: ImageRefs,
    width: u32,
    height: u32,
    rgba8: &[u8],
    opacity: f32,
    interpolation: ImageInterpolation,
) {
    let mut rgb = Vec::with_capacity(rgba8.len() / 4 * 3);
    let mut alpha = Vec::with_capacity(rgba8.len() / 4);
    let opacity = opacity.clamp(0.0, 1.0);
    for pixel in rgba8.chunks_exact(4) {
        rgb.extend_from_slice(&pixel[..3]);
        alpha.push((pixel[3] as f32 * opacity).round() as u8);
    }
    {
        let compressed = flate_pdf_stream(&rgb);
        let mut xobject = pdf.image_xobject(refs.image, &compressed);
        xobject
            .width(i32::try_from(width).unwrap_or(i32::MAX))
            .height(i32::try_from(height).unwrap_or(i32::MAX))
            .bits_per_component(8)
            .interpolate(interpolation == ImageInterpolation::Bilinear);
        xobject.pair(Name(b"Filter"), Name(b"FlateDecode"));
        xobject.color_space().device_rgb();
        if let Some(mask) = refs.mask {
            xobject.pair(Name(b"SMask"), mask);
        }
    }
    if let Some(mask) = refs.mask {
        let compressed = flate_pdf_stream(&alpha);
        let mut mask_xobject = pdf.image_xobject(mask, &compressed);
        mask_xobject
            .width(i32::try_from(width).unwrap_or(i32::MAX))
            .height(i32::try_from(height).unwrap_or(i32::MAX))
            .bits_per_component(8)
            .interpolate(interpolation == ImageInterpolation::Bilinear);
        mask_xobject.pair(Name(b"Filter"), Name(b"FlateDecode"));
        mask_xobject.color_space().device_gray();
    }
}

fn effective_plan_scale(print: &HomePrint, bounds: ModelRect, rect: Rect) -> f32 {
    print.plan_scale.unwrap_or_else(|| {
        let model_width = (bounds.max.x - bounds.min.x).max(0.01);
        let model_height = (bounds.max.y - bounds.min.y).max(0.01);
        let preferred_width_cm = (rect.x2 - rect.x1) / POINTS_PER_CENTIMETER;
        let preferred_height_cm = (rect.y2 - rect.y1) / POINTS_PER_CENTIMETER;
        let inverse = (model_width / preferred_width_cm)
            .max(model_height / preferred_height_cm)
            .ceil()
            .max(1.0);
        1.0 / inverse
    })
}

fn plan_tile_count(print: &HomePrint, bounds: ModelRect, rect: Rect) -> (usize, usize) {
    if print.plan_scale.is_none() {
        return (1, 1);
    }
    let points_scale = effective_plan_scale(print, bounds, rect) * POINTS_PER_CENTIMETER;
    let width = (bounds.max.x - bounds.min.x).max(0.01) * points_scale;
    let height = (bounds.max.y - bounds.min.y).max(0.01) * points_scale;
    let columns = (width / (rect.x2 - rect.x1)).ceil().max(1.0) as usize;
    let rows = (height / (rect.y2 - rect.y1)).ceil().max(1.0) as usize;
    (columns, rows)
}

fn printable_style_role(role: StyleRole) -> bool {
    !matches!(
        role,
        StyleRole::GridMinor
            | StyleRole::GridMajor
            | StyleRole::SelectionOutline
            | StyleRole::SelectionPoint
            | StyleRole::HandleRotation
            | StyleRole::HandleElevation
            | StyleRole::HandleResize
            | StyleRole::HandleHeight
            | StyleRole::HandleArcExtent
            | StyleRole::HandleMoveText
            | StyleRole::HandleRotateText
            | StyleRole::AlignmentFeedback
            | StyleRole::SnapPointFeedback
            | StyleRole::AngleFeedback
            | StyleRole::SelectionRectangle
    )
}

pub(crate) fn draw_primitive(
    content: &mut Content,
    primitive: &DrawPrimitive,
    bounds: ModelRect,
    scale: f32,
    offset: Vec2,
    raster_resource: Option<Name<'_>>,
    font: &PdfFont,
) {
    let map = |point: Vec2| {
        Vec2::new(
            offset.x + (point.x - bounds.min.x) * scale,
            offset.y + (bounds.max.y - point.y) * scale,
        )
    };
    match &primitive.geometry {
        PrimitiveGeometry::Text {
            position_cm,
            angle_radians,
            ..
        } => {
            if let Some(style) = &primitive.style.text {
                let anchor = map(*position_cm);
                let radians = -*angle_radians;
                let cosine = radians.cos();
                let sine = radians.sin();
                for line in style.layout.lines.iter().rev() {
                    let local = Vec2::new(line.baseline.x * scale, -line.baseline.y * scale);
                    let x = anchor.x + cosine * local.x - sine * local.y;
                    let y = anchor.y + sine * local.x + cosine * local.y;
                    draw_rotated_text(
                        content,
                        x,
                        y,
                        (style.size_cm * scale).max(1.0),
                        &line.value,
                        color_rgb(style.color),
                        radians,
                        font,
                    );
                }
            }
        }
        geometry => {
            if let (Some(fill), Some(resource)) =
                (primitive.style.raster_fill.as_ref(), raster_resource)
            {
                content.save_state();
                append_geometry_path(content, geometry, map);
                content.clip_nonzero().end_path();
                draw_raster_fill(content, fill, bounds, map, resource);
                content.restore_state();
            }
            content.save_state();
            let vector_fill = primitive
                .style
                .raster_fill
                .is_none()
                .then_some(primitive.style.fill)
                .flatten();
            if let Some(fill) = vector_fill {
                let [red, green, blue] = color_rgb(fill);
                content.set_fill_rgb(red, green, blue);
            }
            if let Some(stroke) = &primitive.style.stroke {
                let [red, green, blue] = color_rgb(stroke.color);
                content
                    .set_stroke_rgb(red, green, blue)
                    .set_line_width((stroke.width_cm * scale).max(0.1))
                    .set_line_cap(match stroke.cap {
                        LineCap::Butt => LineCapStyle::ButtCap,
                        LineCap::Round => LineCapStyle::RoundCap,
                        LineCap::Square => LineCapStyle::ProjectingSquareCap,
                    })
                    .set_line_join(match stroke.join {
                        LineJoin::Miter => LineJoinStyle::MiterJoin,
                        LineJoin::Round => LineJoinStyle::RoundJoin,
                        LineJoin::Bevel => LineJoinStyle::BevelJoin,
                    })
                    .set_dash_pattern(
                        stroke.dash_pattern_cm.iter().map(|value| value * scale),
                        stroke.dash_offset_cm * scale,
                    );
            }
            append_geometry_path(content, geometry, map);
            match (vector_fill.is_some(), primitive.style.stroke.is_some()) {
                (true, true) => {
                    content.fill_nonzero_and_stroke();
                }
                (true, false) => {
                    content.fill_nonzero();
                }
                (false, true) => {
                    content.stroke();
                }
                (false, false) => {}
            }
            content.restore_state();
        }
    }
}

fn append_geometry_path(
    content: &mut Content,
    geometry: &PrimitiveGeometry,
    map: impl Fn(Vec2) -> Vec2,
) {
    match geometry {
        PrimitiveGeometry::Line { from_cm, to_cm } => {
            let from = map(*from_cm);
            let to = map(*to_cm);
            content.move_to(from.x, from.y).line_to(to.x, to.y);
        }
        PrimitiveGeometry::Polyline { points_cm, closed } => {
            if let Some(first) = points_cm.first() {
                let first = map(*first);
                content.move_to(first.x, first.y);
                for point in &points_cm[1..] {
                    let point = map(*point);
                    content.line_to(point.x, point.y);
                }
                if *closed {
                    content.close_path();
                }
            }
        }
        PrimitiveGeometry::Polygon { points_cm } => {
            if let Some(first) = points_cm.first() {
                let first = map(*first);
                content.move_to(first.x, first.y);
                for point in &points_cm[1..] {
                    let point = map(*point);
                    content.line_to(point.x, point.y);
                }
                content.close_path();
            }
        }
        PrimitiveGeometry::Circle {
            center_cm,
            radius_cm,
        } => {
            let center = map(*center_cm);
            let edge = map(*center_cm + Vec2::X * *radius_cm);
            draw_circle_path(content, center, center.distance(edge));
        }
        PrimitiveGeometry::Text { .. } => {}
    }
}

fn draw_raster_fill(
    content: &mut Content,
    fill: &PlanRasterFill,
    bounds: ModelRect,
    map: impl Fn(Vec2) -> Vec2,
    resource: Name<'_>,
) {
    let determinant = fill.x_axis_cm.x * fill.y_axis_cm.y - fill.x_axis_cm.y * fill.y_axis_cm.x;
    if determinant.abs() <= f32::EPSILON {
        return;
    }
    let (min_x, max_x, min_y, max_y) = if fill.repeat == RasterRepeat::Repeat {
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for point in [
            bounds.min,
            Vec2::new(bounds.max.x, bounds.min.y),
            bounds.max,
            Vec2::new(bounds.min.x, bounds.max.y),
        ] {
            let relative = point - fill.origin_cm;
            let u = (relative.x * fill.y_axis_cm.y - relative.y * fill.y_axis_cm.x) / determinant;
            let v = (fill.x_axis_cm.x * relative.y - fill.x_axis_cm.y * relative.x) / determinant;
            min_x = min_x.min(u);
            max_x = max_x.max(u);
            min_y = min_y.min(v);
            max_y = max_y.max(v);
        }
        (
            min_x.floor() as i32,
            max_x.ceil() as i32,
            min_y.floor() as i32,
            max_y.ceil() as i32,
        )
    } else {
        (0, 1, 0, 1)
    };
    let mut tile_count = 0usize;
    for y in min_y..max_y {
        for x in min_x..max_x {
            tile_count += 1;
            if tile_count > 4096 {
                return;
            }
            let origin = fill.origin_cm + fill.x_axis_cm * x as f32 + fill.y_axis_cm * y as f32;
            let mapped_origin = map(origin);
            let mapped_x = map(origin + fill.x_axis_cm) - mapped_origin;
            let mapped_y = map(origin + fill.y_axis_cm) - mapped_origin;
            content
                .save_state()
                .transform([
                    mapped_x.x,
                    mapped_x.y,
                    mapped_y.x,
                    mapped_y.y,
                    mapped_origin.x,
                    mapped_origin.y,
                ])
                .x_object(resource)
                .restore_state();
        }
    }
}

fn draw_circle_path(content: &mut Content, center: Vec2, radius: f32) {
    let control = radius * 0.552_284_8;
    content
        .move_to(center.x + radius, center.y)
        .cubic_to(
            center.x + radius,
            center.y + control,
            center.x + control,
            center.y + radius,
            center.x,
            center.y + radius,
        )
        .cubic_to(
            center.x - control,
            center.y + radius,
            center.x - radius,
            center.y + control,
            center.x - radius,
            center.y,
        )
        .cubic_to(
            center.x - radius,
            center.y - control,
            center.x - control,
            center.y - radius,
            center.x,
            center.y - radius,
        )
        .cubic_to(
            center.x + control,
            center.y - radius,
            center.x + radius,
            center.y - control,
            center.x + radius,
            center.y,
        )
        .close_path();
}

fn draw_image(content: &mut Content, image: &PdfRasterPage, rect: Rect) {
    let scale =
        ((rect.x2 - rect.x1) / image.width as f32).min((rect.y2 - rect.y1) / image.height as f32);
    let width = image.width as f32 * scale;
    let height = image.height as f32 * scale;
    let x = rect.x1 + ((rect.x2 - rect.x1) - width) / 2.0;
    let y = rect.y1 + ((rect.y2 - rect.y1) - height) / 2.0;
    content
        .save_state()
        .transform([width, 0.0, 0.0, height, x, y])
        .x_object(Name(b"Im1"))
        .restore_state();
}

#[allow(clippy::too_many_arguments)]
fn draw_header_footer(
    content: &mut Content,
    print: &HomePrint,
    format: PageFormat,
    options: &PdfOptions,
    plan_scale_text: &str,
    page_number: usize,
    page_count: usize,
    level_name: &str,
    font: &PdfFont,
) {
    if let Some(header) = &print.header_format {
        let text = expand_header_footer(
            header,
            options,
            plan_scale_text,
            page_number,
            page_count,
            level_name,
        );
        if !text.is_empty() {
            draw_text(
                content,
                format.left,
                format.height - format.top - HEADER_FOOTER_ASCENT,
                HEADER_FOOTER_FONT_SIZE,
                &text,
                [0.0, 0.0, 0.0],
                TextAlign::Center,
                format.width - format.left - format.right,
                font,
            );
        }
    }
    if let Some(footer) = &print.footer_format {
        let text = expand_header_footer(
            footer,
            options,
            plan_scale_text,
            page_number,
            page_count,
            level_name,
        );
        if !text.is_empty() {
            draw_text(
                content,
                format.left,
                format.bottom + HEADER_FOOTER_DESCENT,
                HEADER_FOOTER_FONT_SIZE,
                &text,
                [0.0, 0.0, 0.0],
                TextAlign::Center,
                format.width - format.left - format.right,
                font,
            );
        }
    }
}

fn expand_header_footer(
    template: &str,
    options: &PdfOptions,
    plan_scale: &str,
    page_number: usize,
    page_count: usize,
    level: &str,
) -> String {
    let mut output = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '$' {
            output.push(character);
            continue;
        }
        if chars.peek() == Some(&'$') {
            chars.next();
            output.push('$');
            continue;
        }
        let mut variable = String::new();
        while chars
            .peek()
            .is_some_and(|character| character.is_ascii_alphanumeric())
        {
            variable.push(chars.next().expect("peeked character"));
        }
        let replacement = match variable.as_str() {
            "pageNumber" => page_number.to_string(),
            "pageCount" => page_count.to_string(),
            "planScale" => plan_scale.to_owned(),
            "date" => options.date_text.clone(),
            "time" => options.time_text.clone(),
            "name" => options.home_presentation_name.clone(),
            "file" => options.home_file_name.clone(),
            "level" => level.to_owned(),
            _ => {
                output.push('$');
                output.push_str(&variable);
                continue;
            }
        };
        output.push_str(&replacement);
    }
    output.trim().to_owned()
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    content: &mut Content,
    x: f32,
    y: f32,
    size: f32,
    text: &str,
    color: [f32; 3],
    align: TextAlign,
    available_width: f32,
    font: &PdfFont,
) {
    let estimated_width = font.text_width(text, size);
    let x = match align {
        TextAlign::Left => x,
        TextAlign::Center => x + (available_width - estimated_width) / 2.0,
        TextAlign::Right => x + available_width - estimated_width,
    };
    draw_rotated_text(content, x, y, size, text, color, 0.0, font);
}

#[allow(clippy::too_many_arguments)]
fn draw_rotated_text(
    content: &mut Content,
    x: f32,
    y: f32,
    size: f32,
    text: &str,
    color: [f32; 3],
    angle: f32,
    font: &PdfFont,
) {
    let encoded = font.encode(text);
    let cosine = angle.cos();
    let sine = angle.sin();
    content
        .begin_text()
        .set_fill_rgb(color[0], color[1], color[2])
        .set_font(Name(b"F1"), size)
        .set_text_matrix([cosine, sine, -sine, cosine, x, y])
        .show(Str(&encoded))
        .end_text();
}

fn cp1252_byte(character: char) -> u8 {
    match character {
        '\u{20AC}' => 0x80,
        '\u{201A}' => 0x82,
        '\u{0192}' => 0x83,
        '\u{201E}' => 0x84,
        '\u{2026}' => 0x85,
        '\u{2020}' => 0x86,
        '\u{2021}' => 0x87,
        '\u{02C6}' => 0x88,
        '\u{2030}' => 0x89,
        '\u{0160}' => 0x8A,
        '\u{2039}' => 0x8B,
        '\u{0152}' => 0x8C,
        '\u{017D}' => 0x8E,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201C}' => 0x93,
        '\u{201D}' => 0x94,
        '\u{2022}' => 0x95,
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{02DC}' => 0x98,
        '\u{2122}' => 0x99,
        '\u{0161}' => 0x9A,
        '\u{203A}' => 0x9B,
        '\u{0153}' => 0x9C,
        '\u{017E}' => 0x9E,
        '\u{0178}' => 0x9F,
        character if (' '..='\u{007E}').contains(&character) => character as u8,
        character if ('\u{00A0}'..='\u{00FF}').contains(&character) => character as u8,
        _ => b'?',
    }
}

fn color_rgb(color: Color) -> [f32; 3] {
    [
        ((color.0 >> 16) & 0xFF) as f32 / 255.0,
        ((color.0 >> 8) & 0xFF) as f32 / 255.0,
        (color.0 & 0xFF) as f32 / 255.0,
    ]
}

fn primitive_has_vector_alpha(primitive: &DrawPrimitive) -> bool {
    primitive
        .style
        .fill
        .is_some_and(|color| color.0 >> 24 != 0xFF)
        || primitive
            .style
            .stroke
            .as_ref()
            .is_some_and(|stroke| stroke.color.0 >> 24 != 0xFF)
        || primitive
            .style
            .text
            .as_ref()
            .is_some_and(|text| text.color.0 >> 24 != 0xFF)
}

fn furniture_columns(home: &Home) -> Vec<CsvColumn> {
    let columns = home
        .furniture_visible_property_names
        .iter()
        .map(|name| {
            CsvColumn::from_java_name(name).unwrap_or_else(|| CsvColumn::Custom(name.clone()))
        })
        .collect::<Vec<_>>();
    if columns.is_empty() {
        vec![
            CsvColumn::Name,
            CsvColumn::Width,
            CsvColumn::Depth,
            CsvColumn::Height,
            CsvColumn::Visible,
        ]
    } else {
        columns
    }
}

fn printable_furniture<'a>(
    home: &'a Home,
    print: &HomePrint,
    options: &PdfOptions,
) -> Vec<&'a HomePieceOfFurniture> {
    let selected_levels = print.printed_level_ids.as_ref().cloned().or_else(|| {
        (print.plan_printed || print.view_3d_printed).then(|| {
            home.selected_level_id
                .clone()
                .into_iter()
                .collect::<Vec<_>>()
        })
    });
    let mut output = Vec::new();
    for piece in &home.furniture {
        append_printable_furniture(
            piece,
            selected_levels.as_deref(),
            &options.expanded_furniture_group_ids,
            &mut output,
        );
    }

    if let Some(sort_name) = &home.furniture_sorted_property_name {
        let column = CsvColumn::from_java_name(sort_name)
            .unwrap_or_else(|| CsvColumn::Custom(sort_name.clone()));
        output.sort_by(|left, right| {
            let left_value = furniture_field(home, left, &column, options.furniture_length_format);
            let right_value =
                furniture_field(home, right, &column, options.furniture_length_format);
            let ordering = numeric_or_text_compare(&left_value, &right_value);
            if home.furniture_descending_sorted {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }
    output
}

pub(crate) fn draw_drawing_set_furniture(
    content: &mut Content,
    home: &Home,
    rect: Rect,
    options: &PdfOptions,
    font: &PdfFont,
) {
    let print = home.print.clone().unwrap_or_else(default_print);
    let rows = printable_furniture(home, &print, options);
    let columns = furniture_columns(home);
    draw_furniture(
        content,
        home,
        &rows,
        &columns,
        options.furniture_length_format,
        rect,
        font,
    );
}

fn append_printable_furniture<'a>(
    piece: &'a HomePieceOfFurniture,
    levels: Option<&[ObjectId]>,
    expanded_groups: &[ObjectId],
    output: &mut Vec<&'a HomePieceOfFurniture>,
) {
    let included = levels.is_none_or(|levels| {
        piece
            .level_id
            .as_ref()
            .is_none_or(|level| levels.contains(level))
    });
    if included {
        output.push(piece);
    }
    if expanded_groups.contains(&piece.id) {
        for child in &piece.children {
            append_printable_furniture(child, levels, expanded_groups, output);
        }
    }
}

fn numeric_or_text_compare(left: &str, right: &str) -> Ordering {
    match (left.parse::<f64>(), right.parse::<f64>()) {
        (Ok(left), Ok(right)) => left.total_cmp(&right),
        _ => left
            .to_lowercase()
            .cmp(&right.to_lowercase())
            .then_with(|| left.cmp(right)),
    }
}

fn printed_plan_level_ids<'a>(home: &'a Home, print: &'a HomePrint) -> Vec<&'a ObjectId> {
    match &print.printed_level_ids {
        Some(ids) => ids
            .iter()
            .filter(|id| {
                home.levels
                    .iter()
                    .find(|level| &level.id == *id)
                    .is_some_and(|level| level.viewable)
            })
            .collect(),
        None => home.selected_level_id.iter().collect(),
    }
}

fn level_name<'a>(home: &'a Home, level_id: Option<&ObjectId>) -> &'a str {
    level_id
        .and_then(|id| home.levels.iter().find(|level| &level.id == id))
        .map_or("", |level| level.name.as_str())
}

fn common_printed_level_name<'a>(home: &'a Home, print: &HomePrint) -> &'a str {
    match print.printed_level_ids.as_deref() {
        Some([level_id]) => level_name(home, Some(level_id)),
        Some(_) => "",
        None => level_name(home, home.selected_level_id.as_ref()),
    }
}

fn validate_bounds(bounds: ModelRect) -> Result<(), PdfError> {
    if !bounds.min.is_finite()
        || !bounds.max.is_finite()
        || bounds.min.x > bounds.max.x
        || bounds.min.y > bounds.max.y
    {
        Err(PdfError::InvalidPlanBounds)
    } else {
        Ok(())
    }
}

fn validate_raster(raster: &PdfRasterPage) -> Result<(), PdfError> {
    PdfRasterPage::new(raster.width, raster.height, raster.rgb8.clone()).map(|_| ())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use sh3d_core::{HomePieceOfFurniture, Level};
    use sh3d_render::{PlanDisplayOptions, PlanRasterImage, PlanViewport};

    fn fixture() -> (Home, PlanDisplayList, ModelRect) {
        let mut home = Home::default();
        let level = Level {
            id: "level-1".into(),
            properties: Default::default(),
            name: "Ground floor".into(),
            elevation: 0.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        home.selected_level_id = Some(level.id.clone());
        home.levels.push(level);
        let mut chair = HomePieceOfFurniture::new("chair", "Caf\u{00e9} chair", 45.0, 50.0, 90.0);
        chair.level_id = home.selected_level_id.clone();
        home.furniture.push(chair);
        home.print = Some(HomePrint {
            paper_orientation: PaperOrientation::Portrait,
            paper_width: 612.0,
            paper_height: 792.0,
            paper_top_margin: 36.0,
            paper_left_margin: 36.0,
            paper_bottom_margin: 36.0,
            paper_right_margin: 36.0,
            furniture_printed: true,
            plan_printed: true,
            printed_level_ids: Some(vec!["level-1".into()]),
            view_3d_printed: true,
            plan_scale: Some(0.01),
            header_format: Some("$name - $level - $pageNumber/$pageCount".into()),
            footer_format: Some("$date $time $$ $planScale".into()),
        });
        let bounds = ModelRect::new(Vec2::new(-100.0, -100.0), Vec2::new(100.0, 100.0));
        let viewport = PlanViewport::new(bounds, 1.0);
        let display = PlanDisplayList::from_home(&home, viewport, &PlanDisplayOptions::default());
        (home, display, bounds)
    }

    #[test]
    fn exports_java_component_order_and_header_variables() {
        let (home, display, bounds) = fixture();
        let raster = PdfRasterPage::new(2, 1, vec![255, 0, 0, 0, 0, 255]).unwrap();
        let report = export_home_pdf(
            &home,
            &display,
            bounds,
            Some(&raster),
            &PdfOptions {
                home_presentation_name: "Test home".into(),
                date_text: "2026-08-15".into(),
                time_text: "12:34".into(),
                ..PdfOptions::default()
            },
        )
        .unwrap();
        assert_eq!(report.page_count, 3);
        assert_eq!(
            (
                report.furniture_pages,
                report.plan_pages,
                report.view_3d_pages
            ),
            (1, 1, 1)
        );
        assert!(report.bytes.starts_with(b"%PDF-"));
        let pdf = String::from_utf8_lossy(&report.bytes);
        assert!(pdf.contains("Test home - Ground floor - 1/3"));
        assert!(pdf.contains("2026-08-15 12:34 $ 1/100"));
        assert!(pdf.contains("/Subtype /Image"));
        assert!(pdf.contains("/Filter /FlateDecode"));
        assert!(pdf.contains("/Title (Sweet Home 3D)"));
        assert!(pdf.contains("/Creator (Sweet Home 3D Rust)"));
        assert_eq!(report.semantic_hash64(), 4_811_463_978_748_340_503);
    }

    #[test]
    fn omits_unavailable_3d_page_with_explicit_warning() {
        let (home, display, bounds) = fixture();
        let report =
            export_home_pdf(&home, &display, bounds, None, &PdfOptions::default()).unwrap();
        assert_eq!(report.page_count, 2);
        assert_eq!(report.view_3d_pages, 0);
        assert!(report.warnings.iter().any(|warning| warning.contains("3D")));
    }

    #[test]
    fn selected_pages_support_native_range_copy_and_collation_order() {
        let (home, display, bounds) = fixture();
        let raster = PdfRasterPage::new(1, 1, vec![10, 20, 30]).unwrap();
        let report = export_home_pdf_pages(
            &home,
            &display,
            bounds,
            Some(&raster),
            &PdfOptions::default(),
            Some(&[2, 0, 0]),
        )
        .unwrap();
        assert_eq!(report.page_count, 3);
        assert_eq!(report.furniture_pages, 2);
        assert_eq!(report.plan_pages, 0);
        assert_eq!(report.view_3d_pages, 1);
        assert!(matches!(
            export_home_pdf_pages(
                &home,
                &display,
                bounds,
                Some(&raster),
                &PdfOptions::default(),
                Some(&[3]),
            ),
            Err(PdfError::InvalidPageSelection)
        ));
    }

    #[test]
    fn validates_raster_and_page_format() {
        assert!(matches!(
            PdfRasterPage::new(2, 2, vec![0; 3]),
            Err(PdfError::InvalidRaster)
        ));
        let (mut home, display, bounds) = fixture();
        home.print.as_mut().unwrap().paper_width = 10.0;
        assert!(matches!(
            export_home_pdf(&home, &display, bounds, None, &PdfOptions::default()),
            Err(PdfError::InvalidPageFormat)
        ));
    }

    #[test]
    fn unicode_base_font_retains_windows_1252_and_masks_keep_alpha() {
        assert_eq!(PdfFont::BaseHelvetica.encode("Café €"), b"Caf\xe9 \x80");
        assert_eq!(PdfFont::BaseHelvetica.encode("4'0⅝\" ½"), b"4'0 5/8\" \xbd");
        let mut pdf = Pdf::new();
        write_rgba_xobject(
            &mut pdf,
            ImageRefs {
                image: Ref::new(1),
                mask: Some(Ref::new(2)),
            },
            2,
            1,
            &[255, 0, 0, 255, 0, 0, 255, 128],
            0.5,
            ImageInterpolation::Bilinear,
        );
        let bytes = pdf.finish();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/SMask 2 0 R"));
        assert!(text.contains("/DeviceGray"));
        assert!(text.contains("/Interpolate true"));
    }

    #[test]
    fn every_plan_raster_fill_shares_one_page_xobject_dictionary() {
        let (mut home, _, bounds) = fixture();
        home.print.as_mut().unwrap().furniture_printed = false;
        home.print.as_mut().unwrap().view_3d_printed = false;
        for (index, y) in [-50.0, 50.0].into_iter().enumerate() {
            home.walls.push(sh3d_core::Wall {
                id: format!("wall-{index}").as_str().into(),
                properties: Default::default(),
                x_start: -80.0,
                y_start: y,
                x_end: 80.0,
                y_end: y,
                thickness: 20.0,
                height: Some(250.0),
                height_at_end: None,
                arc_extent: None,
                level_id: home.selected_level_id.clone(),
                wall_at_start_id: None,
                wall_at_end_id: None,
                left_side_color: None,
                left_side_texture: None,
                left_side_shininess: 0.0,
                left_side_baseboard: None,
                right_side_color: None,
                right_side_texture: None,
                right_side_shininess: 0.0,
                right_side_baseboard: None,
                symmetric: true,
                pattern: None,
                top_color: None,
            });
        }
        let display = PlanDisplayList::from_home(
            &home,
            PlanViewport::new(bounds, 1.0),
            &PlanDisplayOptions::default(),
        );
        let fills = display
            .primitives()
            .iter()
            .filter(|primitive| primitive.style.raster_fill.is_some())
            .count();
        assert!(fills >= 2, "walls must paint their pattern as raster fills");
        let report =
            export_home_pdf(&home, &display, bounds, None, &PdfOptions::default()).unwrap();
        let pdf = String::from_utf8_lossy(&report.bytes);
        assert_eq!(pdf.matches("/XObject <<").count(), 1);
        let dictionary = &pdf[pdf.find("/XObject <<").unwrap()..];
        let dictionary = &dictionary[..dictionary.find(">>").unwrap()];
        for index in 1..=fills {
            assert!(dictionary.contains(&format!("/Rf{index} ")), "{dictionary}");
        }
    }

    #[test]
    fn affine_repeat_fill_emits_clipped_tiles_with_exact_basis() {
        let image = Arc::new(PlanRasterImage {
            content_key: "oracle".into(),
            width_px: 1,
            height_px: 1,
            rgba8: Arc::from([255, 255, 255, 255]),
            semantic_hash64: 1,
        });
        let fill = PlanRasterFill {
            image,
            origin_cm: Vec2::ZERO,
            x_axis_cm: Vec2::new(10.0, 0.0),
            y_axis_cm: Vec2::new(0.0, 10.0),
            repeat: RasterRepeat::Repeat,
            opacity: 1.0,
            interpolation: ImageInterpolation::Bilinear,
            tint: None,
        };
        let mut content = Content::new();
        draw_raster_fill(
            &mut content,
            &fill,
            ModelRect::new(Vec2::ZERO, Vec2::splat(20.0)),
            |point| point,
            Name(b"Rf1"),
        );
        let text = String::from_utf8(content.finish().to_vec()).unwrap();
        assert_eq!(text.matches("/Rf1 Do").count(), 4);
        assert!(text.contains("10 0 0 10 0 0 cm"));
        assert!(text.contains("10 0 0 10 10 10 cm"));
    }

    #[test]
    fn distinct_level_plan_api_composes_one_best_fit_page_per_level() {
        let (mut home, display, bounds) = fixture();
        home.levels.push(Level {
            id: "level-2".into(),
            properties: Default::default(),
            name: "First floor".into(),
            elevation: 280.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        });
        let print = home.print.as_mut().unwrap();
        print.furniture_printed = false;
        print.view_3d_printed = false;
        print.plan_scale = None;
        print.printed_level_ids = Some(vec!["level-1".into(), "level-2".into()]);
        let levels = [
            PdfPlanLevel {
                level_id: Some(&home.levels[0].id),
                display: &display,
                bounds_cm: bounds,
            },
            PdfPlanLevel {
                level_id: Some(&home.levels[1].id),
                display: &display,
                bounds_cm: bounds,
            },
        ];
        let report =
            export_home_pdf_plan_levels(&home, &levels, None, &PdfOptions::default()).unwrap();
        assert_eq!(report.plan_pages, 2);
        let pdf = String::from_utf8_lossy(&report.bytes);
        assert!(pdf.contains("Ground floor"));
        assert!(pdf.contains("First floor"));
    }

    #[test]
    fn furniture_table_honors_columns_sorting_and_hidden_rows() {
        let (mut home, display, bounds) = fixture();
        home.print.as_mut().unwrap().plan_printed = false;
        home.print.as_mut().unwrap().view_3d_printed = false;
        home.furniture[0].visible = false;
        home.furniture.push(HomePieceOfFurniture::new(
            "desk",
            "Alpha desk",
            120.0,
            60.0,
            75.0,
        ));
        home.furniture_visible_property_names = vec!["VISIBLE".into(), "NAME".into()];
        home.furniture_sorted_property_name = Some("NAME".into());
        let report =
            export_home_pdf(&home, &display, bounds, None, &PdfOptions::default()).unwrap();
        let pdf = String::from_utf8_lossy(&report.bytes);
        assert!(pdf.contains("Visible"));
        assert!(pdf.contains("false"));
        let alpha = report
            .bytes
            .windows(b"Alpha desk".len())
            .position(|window| window == b"Alpha desk")
            .expect("sorted first furniture row");
        let hidden = report
            .bytes
            .windows(b"false".len())
            .position(|window| window == b"false")
            .expect("hidden furniture row retained");
        assert!(alpha < hidden);
    }

    #[test]
    fn reverse_landscape_uses_java_margin_rotation() {
        let print = HomePrint {
            paper_orientation: PaperOrientation::ReverseLandscape,
            paper_width: 600.0,
            paper_height: 800.0,
            paper_top_margin: 10.0,
            paper_left_margin: 20.0,
            paper_bottom_margin: 30.0,
            paper_right_margin: 40.0,
            ..default_print()
        };
        let format = PageFormat::from_print(&print).unwrap();
        assert_eq!(
            (format.left, format.right, format.top, format.bottom),
            (10.0, 30.0, 40.0, 20.0)
        );
    }

    #[test]
    fn java_print_source_fixture_hash_guard() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing",
        );
        for (name, size, expected_hash) in [
            ("HomePrintableComponent.java", 23_255, 0x90bc_5d64_1e8c_d9cf),
            ("FurnitureTable.java", 134_541, 0xee8e_ff70_d851_2a57),
            ("PlanComponent.java", 317_618, 0x8f76_2efb_8838_f41e),
            ("HomePDFPrinter.java", 4_807, 0xa376_f707_0bb4_4cac),
        ] {
            let bytes = fs::read(root.join(name)).unwrap();
            assert_eq!(bytes.len(), size, "{name}");
            let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
            });
            assert_eq!(hash, expected_hash, "{name}");
        }
    }

    #[test]
    fn windows_tahoma_mode_embeds_identity_font_and_unicode_map_when_available() {
        let path = PathBuf::from(r"C:\Windows\Fonts\tahoma.ttf");
        if !path.exists() {
            return;
        }
        let (mut home, display, bounds) = fixture();
        home.print.as_mut().unwrap().plan_printed = false;
        home.print.as_mut().unwrap().view_3d_printed = false;
        let report = export_home_pdf(
            &home,
            &display,
            bounds,
            None,
            &PdfOptions {
                font_mode: PdfFontMode::EmbeddedTrueType(path),
                ..PdfOptions::default()
            },
        )
        .unwrap();
        let pdf = String::from_utf8_lossy(&report.bytes);
        assert!(pdf.contains("/Encoding /Identity-H"));
        assert!(pdf.contains("/ToUnicode"));
        assert!(pdf.contains("/FontFile2"));
        assert!(!report.bytes.windows(5).any(|window| window == b"Caf??"));
    }

    #[test]
    fn fixed_scale_plan_tiles_in_java_row_major_page_count() {
        let (mut home, _, _) = fixture();
        let bounds = ModelRect::new(Vec2::ZERO, Vec2::splat(500.0));
        let display = PlanDisplayList::from_home(
            &home,
            PlanViewport::new(bounds, 1.0),
            &PlanDisplayOptions::default(),
        );
        let print = home.print.as_mut().unwrap();
        print.furniture_printed = false;
        print.view_3d_printed = false;
        print.plan_scale = Some(0.1);
        print.header_format = None;
        print.footer_format = None;
        let report =
            export_home_pdf(&home, &display, bounds, None, &PdfOptions::default()).unwrap();
        assert_eq!(report.page_count, 6);
        assert_eq!(report.plan_pages, 6);
        assert!(
            !report
                .warnings
                .iter()
                .any(|warning| warning.contains("tiling"))
        );
    }

    #[test]
    fn atomic_writer_replaces_complete_file() {
        let (home, display, bounds) = fixture();
        let report =
            export_home_pdf(&home, &display, bounds, None, &PdfOptions::default()).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("home.pdf");
        write_home_pdf(&path, &report).unwrap();
        assert_eq!(fs::read(path).unwrap(), report.bytes);
    }
}
